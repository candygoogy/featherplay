"""Fails unless the parts of a split test run together ran every test exactly once.

    every_test_ran.py <folder>

The folder holds what each part uploaded: nextest's JUnit report of the tests it ran, and from
one part `all.json`, nextest's list of the whole run made without the split.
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


def problems(expected, parts):
    count = Counter(name for part in parts for name in part)
    if not expected:
        yield "the full list is empty"
    yield from (f"never ran: {name}" for name in sorted(expected - count.keys()))
    yield from (f"not in the full list: {name}" for name in sorted(count.keys() - expected))
    yield from (f"ran {n} times: {name}" for name, n in sorted(count.items()) if n > 1)


def main(folder):
    lists = sorted(Path(folder).rglob("all.json"))
    reports = sorted(Path(folder).rglob("junit.xml"))
    if len(lists) != 1:
        sys.exit(f"::error::expected one full list of tests, found {len(lists)}")
    expected = listed(json.loads(lists[0].read_text(encoding="utf-8")))
    parts = [ran(report.read_text(encoding="utf-8")) for report in reports]
    print(f"{len(expected)} tests, run by {len(parts)} machines: {[len(p) for p in parts]}")
    found = list(problems(expected, parts))
    for problem in found:
        print(f"::error::{problem}")
    sys.exit(1 if found else 0)


if __name__ == "__main__":
    main(sys.argv[1])
