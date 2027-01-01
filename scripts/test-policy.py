import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from runpy import run_path

policy = run_path("scripts/check-policy")


def problems(path, source):
    return list(policy["check_source"](Path(path), source.encode()))


class PolicyTests(unittest.TestCase):
    def test_rust(self):
        for code in (
            "// narrative",
            "/* narrative */",
            "/// TODO: finish\nfn f() {}",
            "#[ignore]\nfn f() {}",
            '#[ignore = "  "] fn f() {}',
            "#[cfg_attr(unix, ignore)] fn f() {}",
            "#![allow(clippy::too_many_arguments)]",
            "#[allow(warnings)] fn f() {}",
            "#[allow(unused_variables)] fn f() {}",
            '#[expect(dead_code, reason = "   ")] fn f() {}',
            "async fn f() { std::thread::sleep(d); }",
            "fn f() { let task = async move { thread::sleep(d); }; }",
            "fn f() { rt.block_on(work()); }",
            "fn f() { let task = async || thread::sleep(d); }",
            "fn f() { futures::executor::block_on(work()); }",
            "#![cfg_attr(unix, allow(clippy::all))]",
            "fn f() { std::todo!() }",
            "fn f() { assert_eq!(x, todo!()); }",
            "fn f() { unimplemented!() }",
        ):
            with self.subTest(code=code):
                self.assertEqual(len(problems("lib.rs", code)), 1)
        self.assertFalse(
            problems(
                "lib.rs",
                """
            //! Crate
            /// Example
            #[ignore = "calls the live provider"]
            #[allow(clippy::type_complexity, reason = "matches callback arguments")]
            fn demo() {
                thread::sleep(duration);
                // SAFETY: the storage outlives the call
                let _ = r#"// TODO: todo!()"#;
            }
        """,
            )
        )

    def test_lua(self):
        for code in (
            "-- narrative",
            "do end -- comment",
            "--[=[narrative]=]",
            "---orphan",
            "---FIXME",
            "require 'naive.resources'",
            'require("naive.pack")',
            'require("naive/internal/foo")',
        ):
            with self.subTest(code=code):
                self.assertEqual(len(problems("runtime/pack/opt/test/view.lua", code)), 1)
        self.assertFalse(
            problems(
                "runtime/pack/opt/test/init.lua",
                """
-- Catalog metadata
---Read the input.
---@param x string
local function f(x)
  local a = [=[-- TODO require("naive.pack")]=]
  return x --[=[@as string[]]=]
end
-- https://example.org/issue/12
require("naive.ui")
""".lstrip(),
            )
        )
        self.assertTrue(problems("runtime/pack/opt/test/init.lua", "-- title\n-- narrative"))
        self.assertTrue(problems("examples/demo.lua", "require 'naive.resources_restart'"))
        self.assertFalse(
            problems("runtime/lua/naive/resources.lua", "require 'naive.resources_restart'")
        )

    def test_render_effects(self):
        path = "runtime/lua/naive/components/demo.lua"
        for spec in (
            'naive.ui.float { render = %s }',
            'naive.resources.create({ ["render"] = %s })',
            'naive.resources.get_or_create { uri = "test://1", render = %s }',
            'naive.resources.register("conversation", { open = find, render = %s })',
            'naive.resources.register("test", { open = function(uri) return { render = %s } end })',
        ):
            for effect in ("naive.ui.redraw()", "naive.defer(0, fn)", "naive.system(args)"):
                code = spec % ("function(ctx) if ctx then " + effect + " end end")
                with self.subTest(spec=spec, effect=effect):
                    self.assertIn("outside render", "\n".join(problems(path, code)))
        self.assertFalse(problems(path, """
            local render = "setup"
            naive.resources.create {
                [render] = function() naive.ui.redraw() end,
                render = function() return view end,
            }
            naive.ui.float {
                render = function()
                    return { on_click = function() naive.ui.redraw() end }
                end,
                on_change = function() naive.defer(0, fn) end,
            }
            local data = { render = function() naive.system(args) end }
        """))

    def test_runtime_entry_points(self):
        transport = "crates/naive-backend/src/transport.rs"
        call = "rt.block_on(work())"
        self.assertTrue(problems(transport, f"fn connect() {{ {call} }}"))
        worker = f"std::thread::Builder::new().spawn(move || {call})"
        self.assertFalse(problems(transport, f"fn connect() {{ {worker} }}"))
        self.assertTrue(problems(transport, f"fn other() {{ {worker} }}"))
        self.assertTrue(
            problems("crates/naive-backend/src/process.rs", f"fn capture() {{ {worker} }}")
        )

    def test_sync_worker(self):
        self.assertFalse(
            problems("lib.rs", "async fn f() { spawn_blocking(move || std::thread::sleep(d)); }")
        )

    def test_session_scans(self):
        for condition in ("s.id == id", "s.active", "s.uuid == target and s.ready"):
            code = f"for _, s in ipairs(naive.sessions.list({{ writable = true }})) do if {condition} then return s end end"
            self.assertIn("filter naive.sessions.list", problems("plugin.lua", code)[0])
        for condition in (
            "s.parent == id",
            "s.active or s.busy",
            "s.active\nor s.busy",
            "s.id == id or s.parent == id",
        ):
            code = (
                f"for _, s in ipairs(naive.sessions.list()) do if {condition} then return s end end"
            )
            self.assertFalse(problems("plugin.lua", code))

    def test_crate_boundaries(self):
        def graph(source, target, kind):
            return [
                {
                    "name": source,
                    "manifest_path": source,
                    "dependencies": [{"name": target, "rename": "alias", "kind": kind}],
                },
                {"name": target, "manifest_path": target, "dependencies": []},
            ]

        for kind in (None, "build", "dev"):
            for source, target in (
                ("naive-tui", "naive-runtime"),
                ("naive-cli", "naive-ui"),
                ("naive-vt", "naive-tui"),
                ("naive-media", "naive-backend"),
                ("naive-lua", "naive-runtime"),
                ("naive-process", "naive-backend"),
            ):
                self.assertTrue(list(policy["check_graph"](graph(source, target, kind))))

        store_graph = lambda target: [
            {
                "name": "naive-store",
                "manifest_path": "store",
                "dependencies": [{"name": target, "kind": None}],
            },
            {"name": target, "manifest_path": target, "dependencies": []},
        ]
        self.assertFalse(list(policy["check_graph"](store_graph("naive-core"))))
        self.assertTrue(list(policy["check_graph"](store_graph("naive-client"))))


class GuidelineTests(unittest.TestCase):
    def test_domains(self):
        cases = {
            "runtime/lua/naive/components/sidebar.lua": {"public-lua-api", "rendering"},
            "runtime/lua/naive/session_rows.lua": {"public-lua-api", "rendering"},
            "runtime/lua/naive/skills.lua": {"public-lua-api", "rendering"},
            "runtime/lua/naive/markdown.lua": {"public-lua-api", "rendering"},
            "runtime/lua/naive/sources/cache.lua": {"public-lua-api", "rendering"},
            "runtime/lua/naive/worktrunk/client.lua": {"public-lua-api", "rendering"},
            "runtime/lua/naive/backends/claude/init.lua": {"backend-adapters", "public-lua-api"},
            "runtime/lua/naive/scope.lua": {"public-lua-api", "resource-lifecycle"},
            "crates/naive-backend/tests/adapters/main.rs": {
                "backend-adapters", "rust-ownership", "testing-integrity",
            },
            "README.md": set(),
        }
        for path, expected in cases.items():
            with self.subTest(path=path):
                matches = policy["guidelines"]({Path(path)})
                self.assertEqual({guide.stem for guide, _ in matches}, expected)


class SelectionTests(unittest.TestCase):
    def setUp(self):
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        shutil.copytree(".agents/guidelines", self.root / ".agents/guidelines")
        self.git("init", "-q")
        self.write(".gitignore", "ignored.lua")
        self.write("runtime/lua/naive/images.lua", "return {}")
        self.write("old.rs", "fn old() { todo!(); }")
        self.commit()

    def git(self, *args):
        subprocess.run(
            ["git", "-c", "user.name=Test", "-c", "user.email=test@example.org",
             "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", *args],
            cwd=self.root, env=self.env, check=True,
        )

    def write(self, path, content):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content)

    def commit(self):
        self.git("add", ".")
        self.git("commit", "-qm", "test: add fixture")

    def run_policy(self, *args, status=0):
        result = subprocess.run(
            [sys.executable, Path("scripts/check-policy").resolve(), *args],
            cwd=self.root, env=self.env, text=True, capture_output=True,
        )
        self.assertEqual(result.returncode, status, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def test_local_changes(self):
        self.assertIn("No applicable", self.run_policy("--guidelines", "--modified"))
        self.write("bad name.rs", "fn main() { todo!(); }")
        self.git("add", "bad name.rs")
        self.write("runtime/lua/naive/images.lua", 'require("naive.internal")')
        self.write("runtime/lua/naive/backends/new.lua", "-- narrative")
        self.write("ignored.lua", "-- narrative")
        output = self.run_policy("--guidelines", "--modified")
        self.assertEqual(output.count("public-lua-api.md"), 1)
        for name in ("backend-adapters", "rust-ownership", "rendering", "resource-lifecycle"):
            self.assertIn(name + ".md", output)
        output = self.run_policy("--verify", "--modified", status=1)
        for path in ("bad name.rs", "images.lua", "new.lua"):
            self.assertIn(path + ":1:", output)
        for path in ("ignored.lua", "old.rs"):
            self.assertNotIn(path, output)

    def test_branch_and_removed_paths(self):
        self.git("mv", "runtime/lua/naive/images.lua", "renamed.lua")
        self.write("bad.lua", "-- narrative")
        self.git("rm", "-q", "old.rs")
        self.commit()
        self.assertIn("No automated", self.run_policy("--verify", "--modified"))
        output = self.run_policy("--verify", "--base", "HEAD^", status=1)
        self.assertIn("rendering.md", output)
        self.assertIn("rust-ownership.md", output)
        self.assertIn("bad.lua:1:", output)
        self.assertIn("merge base", self.run_policy("--verify", "--base", "missing", status=2))

    def test_invalid_manifest_keeps_source_diagnostics(self):
        self.write("Cargo.toml", "[invalid")
        self.write("bad.lua", "-- narrative")
        output = self.run_policy("--verify", "--modified", status=1)
        self.assertIn("bad.lua:1:", output)
        self.assertIn("cargo metadata", output)

    def test_full_policy_is_independent_of_guidance(self):
        self.write(".agents/guidelines/rust-ownership.md", '+++\npaths = ["nothing"]\n+++\n# Rust')
        self.assertIn("old.rs:1:", self.run_policy("--verify", status=1))
        self.write("old.rs", "fn changed() { todo!(); }")
        self.assertIn("old.rs:1:", self.run_policy("--verify", "--modified", status=1))

    def test_guide_validation(self):
        self.write(".agents/guidelines/invalid.md", '+++\npaths = "*.rs"\n+++\n# Invalid')
        self.assertIn("invalid.md", self.run_policy("--guidelines", status=2))


if __name__ == "__main__":
    unittest.main(argv=[__file__])
