#!/usr/bin/env python3
"""Regression checks for Windows and macOS path collisions."""

import pathlib
import runpy
import unittest

case_collisions = runpy.run_path(str(pathlib.Path(__file__).with_name("windows-paths.py")))["case_collisions"]


class CaseCollisions(unittest.TestCase):
    def test_case_only_differences(self):
        for pair in [
            ["src/Wallet/a.ts", "src/wallet/b.ts"],
            ["components/Foo/index.ts", "components/foo.ts"],
            ["src/assets/logo.png", "src/Assets"],
            ["src/PoolIcon.tsx", "src/poolIcon.ts"],
            ["A.md", "a.md"],
        ]:
            with self.subTest(pair=pair):
                self.assertTrue(case_collisions(pair))
                self.assertEqual(case_collisions(pair), case_collisions(pair[::-1]))

    def test_shared_directory_and_distinct_parents_are_allowed(self):
        self.assertEqual(case_collisions(["a/Foo/index.ts", "a/Foo/utils.ts", "b/foo.ts", "a/Foo.ts"]), [])


if __name__ == "__main__":
    unittest.main()
