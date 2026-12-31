import unittest

from ci_scope import changed_paths, scope


class Scope(unittest.TestCase):
    def test_site_docs_and_package_lists_in_any_mix_leave_the_app_alone(self):
        for paths in (
            {"site/src/pages/index.astro"},
            {"README.md"},
            {"packaging/winget/candygoogy.featherplay.yaml"},
            {"README.md", "docs/linux.md", "site/a.ts", "packaging/scoop/featherplay.json"},
        ):
            self.assertFalse(scope(paths)["desktop"], paths)

    def test_one_other_file_starts_every_app_test(self):
        for path in (
            "apps/featherplay/src/main.rs", "Cargo.lock", "CHANGELOG.md", "THIRD_PARTY.md", "LICENSE",
            "docs/notes.txt", "packaging/linux/README.txt", "crates/streams/README.md", "sites/a",
            ".github/workflows/ci.yml", "relay/src/index.ts",
        ):
            self.assertTrue(scope({"README.md", "site/a.ts", path})["desktop"], path)

    def test_only_winget_files_start_the_winget_check(self):
        self.assertTrue(scope({"packaging/winget/a.yaml"})["winget"])
        self.assertFalse(scope({"packaging/scoop/featherplay.json"})["winget"])

    def test_what_cannot_be_told_tests_everything(self):
        for event, base, head in (
            ("schedule", "", ""), ("workflow_dispatch", "a", "b"), ("push", "0" * 40, ""),
            ("push", "", ""), ("pull_request", "a", ""), ("push", "no-such-commit", ""),
        ):
            self.assertIsNone(changed_paths(event, base, head), (event, base))
        self.assertEqual(scope(None), {"desktop": True, "winget": True})


if __name__ == "__main__":
    unittest.main()
