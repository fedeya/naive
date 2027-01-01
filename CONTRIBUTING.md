# Contributing to Naive

Read [the design notes](idea.md#where-a-feature-belongs) before adding a feature. Try sketching it as a Lua plugin first. The [development guide](docs/guide.md#development) covers the Rust workspace, Lua tests and headless previews.

## Set up a checkout

Install [mise](https://mise.jdx.dev/), Python 3 and the native build tools for your platform (Xcode Command Line Tools on macOS or a C/C++ compiler, CMake and pkg-config on Linux). Review `mise.toml`, then run these commands from the repository root.

```sh
mise trust
mise install
mise run setup
```

The setup task installs [hk](https://hk.jdx.dev/) for this clone. Before each commit it checks Rust formatting when Rust files are staged and parses staged Lua files with StyLua. New Lua files must also pass `mise exec -- stylua --check path/to/file.lua`. To format a file, omit `--check`.

With [Worktrunk](https://worktrunk.dev/), approve the project hook after reviewing `.config/wt.toml`. Naive offers to review and remember the approval when you create a worktree with `checkouts.worktrunk()`. The hook runs installation and setup in the background for new worktrees. If mise asks for trust in a new checkout, review its configuration and run the commands above there.

## Engineering guidelines

Run `mise guidelines --modified` and read the listed guides. For example, editing `runtime/lua/naive/components/sidebar.lua` selects the public Lua API and rendering guides. Run `mise verify --modified` to list the same guides and check the selected files. A violation prints the location and exits with a failure. Review warnings are advisory.

Both tasks take the same options.

| Scope | Files |
| --- | --- |
| `--modified` | Working tree compared with `HEAD`, including staged, unstaged and non-ignored untracked files. |
| `--base origin/main` | Working tree compared with the merge base of `HEAD` and the given ref. Includes branch commits and local changes. |
| No options | All tracked and non-ignored untracked files. |

Discovery includes deleted paths and both sides of renames. Verification reads the current contents of regular Rust and Lua files, checks workspace dependencies for Cargo manifests and lockfiles, and runs checker tests for changes to the checker or its tests. Use the [source policy](#source-policy) and behavior tests for the full review. The hook and CI still check the complete tracked source.

To add a guide, create a Markdown file under [`.agents/guidelines/`](.agents/guidelines/) with TOML front matter and a title. Paths are case-sensitive repository-relative patterns. `*` also matches directory separators. A file can select several guides.

```md
+++
paths = ["runtime/lua/naive/backends/*", "runtime/types/backend.lua"]
+++
# Backend adapters
```

Keep examples close to the affected callers. Put deterministic checks in `scripts/check-policy` with passing and failing cases in `scripts/test-policy.py`. The checker selects checks independently of the Markdown so changes to a guide cannot disable source checks.

## Source policy

Run `mise install` in existing checkouts to pick up uv. The first check may download Python and the pinned Tree-sitter parsers into uv's cache. The pre-commit hook and `mise run fmt` run `scripts/check-policy` across tracked Rust and Lua files and the Cargo workspace. Run `scripts/check-policy --test` for the checker fixtures.

- Use names, tests and documentation for explanations. Keep Rustdoc, `// SAFETY: ...` for unsafe code, LuaLS annotations, Lua function docs and the first `-- description` in an optional plugin's `init.lua`. A line comment starting with an HTTP(S) URL can reference an upstream constraint. Keep TODO, FIXME, HACK and XXX markers out of comments.
- Replace Rust `todo!` and `unimplemented!` with working code. Give ignored tests a concrete reason with `#[ignore = "reason"]`. Keep `allow` and `expect` local and specific, with a nonempty `reason = "..."`.
- `mise run lint` rejects redundant and implicit clones, large arguments passed by value, holding synchronous locks or RefCell borrows across await points, `Box::leak` and Tokio handle blocking. Ownership transfers and shared handles can still use `Clone`.
- The source check flags explicit `block_on` calls outside the two backend thread entry points and direct `thread::sleep` calls in async functions and blocks. Check aliases, macros and blocking library calls during review.
- Keep I/O and subscriptions out of [render callbacks](docs/ui.md#loading-data-for-renderers). Use `naive.sessions.list({ active = true })[1]`, `{ id = id }` or `{ uuid = uuid }` for one session. The checker flags simple loops that copy the full list and select by one of these fields.
- The [rendering guide](.agents/guidelines/rendering.md) lists direct effects caught in inline Lua renderers. Aliases and indirect calls still require runtime checks.
- The allowed direct workspace dependencies live in `EDGES` in the checker. Only TUI development targets can use the extra TUI to runtime edge. Explain new edges in the PR. Cargo metadata resolves renamed dependencies.
- Plugins use `naive.pack` and `naive.resources` through the host. Their constructors, the resource restart helper, `naive._*` and `naive.internal` are private. The checker inspects literal `require` calls. Review dynamic imports and aliases separately.

Run `scripts/check-policy --review origin/main` to see review warnings. PR CI flags edits to verification infrastructure and removed test or assertion lines. A warning can result from a moved assertion. Review the diff before deciding whether coverage changed.

## Develop and test

| Command | What it does |
| --- | --- |
| `mise run dev` | Open this checkout with isolated session data and live Lua modules. |
| `mise run fmt` | Check Rust and Lua across the checkout. |
| `mise run lint` | Run Clippy on all workspace targets with warnings treated as errors. |
| `mise run test` | Run the offline workspace tests, including the Lua suite. |
| `mise run ci` | Run the three checks in order. |

Tests, Clippy, `scripts/dev` and `scripts/preview` use [Mr. Boxington](https://github.com/jdx/mr-boxington) to reuse builds across worktrees. For a focused run, try `mise exec -- mbx test --locked -p naive-runtime lua_specs`.

With [`shared_incremental_any_path`](.mbx.toml), the first edit in a new worktree can reuse incremental state from a cached build. Later edits stay private to that worktree. This uses extra cache space and requires Rust 1.100 or newer. On stable Rust, mbx sets `RUSTC_BOOTSTRAP=1` for affected compiler processes. Set `MBX_SHARED_INCREMENTAL_ANY_PATH=0` to opt out.

The [development launcher](scripts/build-dev) lets mbx manage a separate target for each checkout. Automatic garbage collection covers those targets and the shared build cache. Run `mise exec -- mbx gc --dry-run` to preview cleanup. The [private executable and sessions](docs/preview.md#iterate) stay with the worktree. The previous `.git/naive-target` directory is left untouched.

GitHub Actions runs formatting, Clippy and tests in parallel on Linux for pull requests and pushes to `main`. Only pushes to `main` also run the test suite on macOS. A new push to a PR cancels its previous run. Pushes to `main` run independently so each build can finish and save its cache.

CI skips optimization for workspace tests to speed up rebuilds. Dependencies keep their package-specific settings from `Cargo.toml`. To reproduce the CI profile locally, run `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_OPT_LEVEL=0 mise run test`.

Clippy uses the Mr. Boxington action with incremental compilation. Test jobs set `MBX_SHARED_INCREMENTAL=false` to keep compiled artifacts in the cache and leave out the extra state rustc uses to recompile edited crates. Local development keeps its incremental builds.

CI restores an mbx bundle, compiles with `mise run test --no-run` and saves the build before running the suite. A failing test still fails the job and the next run can reuse the build. Each platform gets a cache keyed by the test optimization level, tool versions, workspace manifests and lockfile. Main and same-repository PRs can save builds. Fork PRs only restore them.

Linux builds `libghostty-vt` from source with Zig. After compiling tests, CI saves the static library separately so both Clippy and tests can reuse it via `GHOSTTY_VT_LIB_DIR`. This cache requires an exact match on platform, architecture, Zig version and the `ghostty-vt-sys` checksum from `Cargo.lock`. On a miss, the crate builds the library as usual.

Use [Conventional Commits](https://www.conventionalcommits.org/) with an English subject. Include tests and describe how you verified the change.
