"""Fails unless the parts of a split test run together ran every test exactly once.

    every_test_ran.py <folder>

The folder holds what each part uploaded: a report of the tests it ran (nextest's `junit.xml`
or Playwright's `ran.json`), and one `all.json`, the same tool's list of the whole run made
without the split.
"""

import json
import sys
import xml.etree.ElementTree as ET
from collections import Counter
from pathlib import Path


def listed(report):
    return {
        f"{suite['binary-id']} {name}"
        for suite in report["rust-suites"].values()
        for name, case in suite["testcases"].items()
        if case["filter-match"]["status"] == "matches"
    }


def ran(junit):
    return [
        f"{suite.get('name')} {case.get('name')}"
        for suite in ET.fromstring(junit).iter("testsuite")
        for case in suite.iter("testcase")
        if case.find("skipped") is None
    ]


def browser_tests(report, results=False):
    """The tests in a report, or only those that have a result and weren't skipped."""

    def under(suite):
        for spec in suite.get("specs", []):
            for test in spec["tests"]:
                if not results or any(result["status"] != "skipped" for result in test["results"]):
                    yield f"{test['projectName']} {spec['file']}:{spec['line']} {spec['id']}"
        for inner in suite.get("suites", []):
            yield from under(inner)

    return [name for suite in report["suites"] for name in under(suite)]


def read(path):
    text = path.read_text(encoding="utf-8")
    if path.suffix == ".xml":
        return ran(text)
    report = json.loads(text)
    return browser_tests(report, path.name == "ran.json") if "suites" in report else listed(report)


def problems(expected, parts):
    count = Counter(name for part in parts for name in part)
    if not expected:
        yield "the full list is empty"
    yield from (f"never ran: {name}" for name in sorted(expected - count.keys()))
    yield from (f"not in the full list: {name}" for name in sorted(count.keys() - expected))
    yield from (f"ran {n} times: {name}" for name, n in sorted(count.items()) if n > 1)


def main(folder):
    lists = sorted(Path(folder).rglob("all.json"))
    reports = sorted([*Path(folder).rglob("junit.xml"), *Path(folder).rglob("ran.json")])
    if len(lists) != 1:
        sys.exit(f"::error::expected one full list of tests, found {len(lists)}")
    expected = set(read(lists[0]))
    parts = [read(report) for report in reports]
    print(f"{len(expected)} tests, run by {len(parts)} machines: {[len(p) for p in parts]}")
    found = list(problems(expected, parts))
    for problem in found:
        print(f"::error::{problem}")
    sys.exit(1 if found else 0)


if __name__ == "__main__":
    main(sys.argv[1])
