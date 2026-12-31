import unittest

from every_test_ran import browser_tests, listed, problems, ran


class EveryTestRan(unittest.TestCase):
    def test_reads_only_what_the_run_selects(self):
        case = lambda status: {"filter-match": {"status": status}}
        report = {"rust-suites": {"app": {"binary-id": "app", "testcases": {
            "a::one": case("matches"), "a::ignored": case("mismatch")}}}}
        self.assertEqual(listed(report), {"app a::one"})

    def test_reads_what_a_part_ran(self):
        junit = """<testsuites><testsuite name="app"><testcase name="a::one"/>
            <testcase name="a::two"><skipped/></testcase></testsuite></testsuites>"""
        self.assertEqual(ran(junit), ["app a::one"])

    def test_reads_browser_tests_in_nested_suites(self):
        spec = {"id": "x-1", "file": "bar.spec.ts", "line": 3, "tests": [{"projectName": "timing"}]}
        report = {"suites": [{"specs": [spec], "suites": [{"specs": [spec | {"id": "x-2"}]}]}]}
        self.assertEqual(browser_tests(report), ["timing bar.spec.ts:3 x-1", "timing bar.spec.ts:3 x-2"])

    def test_counts_a_browser_test_only_with_a_result(self):
        case = lambda name, *results: {"id": name, "file": "bar.spec.ts", "line": 3, "tests": [
            {"projectName": "timing", "results": [{"status": status} for status in results]}]}
        report = {"suites": [{"specs": [case("ran", "passed"), case("skipped", "skipped"), case("never")]}]}
        self.assertEqual(browser_tests(report, True), ["timing bar.spec.ts:3 ran"])
        self.assertEqual(len(browser_tests(report)), 3)

    def test_accepts_every_test_once(self):
        self.assertEqual(list(problems({"a", "b", "c"}, [["a", "c"], ["b"]])), [])

    def test_reports_gaps_doubles_strangers_and_an_empty_list(self):
        self.assertEqual(list(problems({"a", "b"}, [["a"], ["a", "x"]])),
                         ["never ran: b", "not in the full list: x", "ran 2 times: a"])
        self.assertEqual(list(problems(set(), [])), ["the full list is empty"])


if __name__ == "__main__":
    unittest.main()
