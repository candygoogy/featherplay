"""Says what a push or pull request can affect, for ci.yml's `paths` job.

Writes `desktop` (the app's tests must run) and `winget` (its manifests changed) to
GITHUB_OUTPUT. Anything it can't tell, and every scheduled or manual run, tests the app.
"""

import os
import subprocess

# Nothing the app, its packages or their tests read. CHANGELOG.md, THIRD_PARTY.md and LICENSE
# are packaging inputs, so they aren't here. The website has its own workflow, site.yml.
DOCS = {"README.md", "ARCHITECTURE.md", "CONTRIBUTING.md", "RELEASING.md", "SECURITY.md"}
FOLDERS = ("site/", "packaging/winget/", "packaging/scoop/")


def outside_the_app(path):
    return path in DOCS or path.startswith(FOLDERS) or (path.startswith("docs/") and path.endswith(".md"))


def changed_paths(event, base, head):
    """The changed paths, or None when they can't be told."""
    if event not in {"pull_request", "push"} or not base or base == "0" * 40:
        return None
    # Check both the tested merge and the PR's own diff from its merge base.
    ranges = [f"{base}..HEAD"]
    if event == "pull_request":
        if not head:
            return None
        ranges.append(f"{base}...{head}")
    paths = set()
    for revision in ranges:
        # Both sides of a rename count.
        diff = subprocess.run(
            ["git", "diff", "--no-renames", "--name-only", "-z", "--ignore-submodules=none", revision, "--"],
            stdout=subprocess.PIPE,
        )
        if diff.returncode or not diff.stdout.endswith(b"\0"):
            return None
        paths.update(os.fsdecode(path) for path in diff.stdout[:-1].split(b"\0"))
    return paths


def scope(paths):
    if paths is None:
        return {"desktop": True, "winget": True}
    return {
        "desktop": not all(map(outside_the_app, paths)),
        "winget": any(path.startswith("packaging/winget/") for path in paths),
    }


if __name__ == "__main__":
    env = os.environ
    found = scope(changed_paths(env["GITHUB_EVENT_NAME"], env.get("BASE"), env.get("PR_HEAD")))
    with open(env["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        for name, value in found.items():
            line = f"{name}={str(value).lower()}"
            print(line)
            print(line, file=out)
