from __future__ import annotations

from pathlib import Path
import tempfile
import unittest

from rust_modules import ModuleFiles, is_test_only, module_files


class RustModulesTests(unittest.TestCase):
    def _walk(self, files: dict[str, str], roots: tuple[str, ...] = ("src/lib.rs",)) -> ModuleFiles:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for name, contents in files.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(contents, encoding="utf-8")
            return module_files(root, [root / name for name in roots])

    def test_cfg_is_test_only_when_no_normal_build_can_satisfy_it(self) -> None:
        for expression, expected in (
            ("test", True),
            ("all(test, unix)", True),
            ("all(unix, any(test))", True),
            ('any(target_os = "macos", test)', False),
            ("not(test)", False),
            ("not(not(test))", True),
            ('all(not(test), target_os = "macos")', False),
            ('feature = "test"', False),
        ):
            with self.subTest(expression=expression):
                self.assertEqual(is_test_only(f"#[cfg({expression})]"), expected)
        self.assertTrue(is_test_only('#[cfg(unix)]\n#[cfg(test)]\n#[path = "x.rs"]'))
        self.assertFalse(is_test_only("#[allow(dead_code)]"))

    def test_follows_nested_path_and_inline_modules(self) -> None:
        modules = self._walk(
            {
                "src/lib.rs": (
                    "mod plain;\npub(crate) mod folder;\n"
                    '#[cfg(target_os = "macos")]\nmod mac;\n'
                    "#[cfg(test)]\nmod tests;\n"
                ),
                "src/plain.rs": (
                    "mod child;\n"
                    '#[path = "render.rs"]\nmod draw;\n'
                    "#[cfg(test)]\nmod inner { mod deep; }\n"
                ),
                "src/plain/child.rs": "",
                "src/plain/inner/deep.rs": "",
                "src/render.rs": "mod below;",
                "src/below.rs": "",
                "src/folder/mod.rs": "mod leaf;",
                "src/folder/leaf.rs": "",
                "src/mac.rs": "",
                "src/tests.rs": "mod helper;",
                "src/tests/helper.rs": "",
            }
        )
        self.assertEqual(modules.unresolved, [])
        self.assertEqual(
            modules.shipped,
            {
                "src/lib.rs",
                "src/plain.rs",
                "src/plain/child.rs",
                "src/render.rs",
                "src/below.rs",
                "src/folder/mod.rs",
                "src/folder/leaf.rs",
                "src/mac.rs",
            },
        )
        self.assertEqual(
            modules.test_only,
            {"src/tests.rs", "src/tests/helper.rs", "src/plain/inner/deep.rs"},
        )

    def test_a_file_shared_with_a_normal_build_ships_from_either_direction(self) -> None:
        shared = '#[cfg(test)]\n#[path = "shared.rs"]\nmod a;\n'
        normal = '#[path = "shared.rs"]\nmod b;\n'
        for source in (shared + normal, normal + shared):
            with self.subTest(source=source):
                modules = self._walk(
                    {
                        "src/lib.rs": source,
                        "src/shared.rs": "mod leaf;",
                        "src/leaf.rs": "",
                    }
                )
                self.assertEqual(
                    modules.shipped, {"src/lib.rs", "src/shared.rs", "src/leaf.rs"}
                )
                self.assertEqual(modules.test_only, set())

    def test_ignores_declarations_in_comments_and_literals(self) -> None:
        modules = self._walk(
            {
                "src/lib.rs": (
                    "// mod commented;\n/* mod blocked; */\n"
                    'const A: &str = "mod quoted; {";\n'
                    'const B: &str = r#"\nmod raw; { "#;\n'
                    "const C: char = '{';\nfn f<'a>(x: &'a str) {}\n"
                    "mod real;\n"
                ),
                "src/real.rs": "",
            }
        )
        self.assertEqual(modules.unresolved, [])
        self.assertEqual(modules.shipped, {"src/lib.rs", "src/real.rs"})

    def test_reports_a_declaration_without_a_file(self) -> None:
        modules = self._walk({"src/lib.rs": "mod gone;"})
        self.assertEqual(modules.unresolved, ["src/lib.rs: gone.rs"])


if __name__ == "__main__":
    unittest.main()
