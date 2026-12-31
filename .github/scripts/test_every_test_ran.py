import unittest

from every_test_ran import listed, problems, ran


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

    def test_accepts_every_test_once(self):
        self.assertEqual(list(problems({"a", "b", "c"}, [["a", "c"], ["b"]])), [])

    def test_reports_gaps_doubles_strangers_and_an_empty_list(self):
        self.assertEqual(list(problems({"a", "b"}, [["a"], ["a", "x"]])),
                         ["never ran: b", "not in the full list: x", "ran 2 times: a"])
        self.assertEqual(list(problems(set(), [])), ["the full list is empty"])


if __name__ == "__main__":
    unittest.main()
