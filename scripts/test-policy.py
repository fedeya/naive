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


if __name__ == "__main__":
    unittest.main(argv=[__file__])
