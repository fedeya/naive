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
            #[allow(clippy::type_complexity)]
            fn demo() {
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

    def test_crate_boundaries(self):
        def graph(kind):
            return [
                {
                    "name": "naive-tui",
                    "manifest_path": "tui",
                    "dependencies": [{"name": "naive-runtime", "rename": "alias", "kind": kind}],
                },
                {"name": "naive-runtime", "manifest_path": "runtime", "dependencies": []},
            ]

        self.assertFalse(list(policy["check_graph"](graph("dev"))))
        for kind in (None, "build"):
            self.assertTrue(list(policy["check_graph"](graph(kind))))


if __name__ == "__main__":
    unittest.main(argv=[__file__])
