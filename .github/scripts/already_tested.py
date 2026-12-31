"""Says whether a run of this repository already passed all tests on the same content.

    already_tested.py <workflow file> <artifact name> [<path>]

A run whose tests all passed uploads an artifact named after what it tested. That counts only
if the artifact hasn't expired, its run was that workflow's in this repository (not a fork's)
and succeeded as a whole, and the run's own commit has the same files as HEAD at <path>
(everything without one). Any other answer, and any error, prints `false`: test again.
"""

import json
import os
import subprocess
import sys


def api(path):
    return json.loads(subprocess.run(["gh", "api", path], check=True, stdout=subprocess.PIPE).stdout)


def tree_of(repo, commit, path, get):
    tree = get(f"repos/{repo}/git/commits/{commit}")["tree"]["sha"]
    if path:
        entries = get(f"repos/{repo}/git/trees/{tree}")["tree"]
        tree = next(entry["sha"] for entry in entries if entry["path"] == path)
    return tree


def passed_run(repo, repo_id, workflow, name, tree, path=None, get=api):
    """The address of the run that proves it, or None."""
    for artifact in get(f"repos/{repo}/actions/artifacts?name={name}&per_page=100")["artifacts"]:
        source = artifact["workflow_run"]
        if artifact["name"] != name or artifact["expired"]:
            continue
        if {source["repository_id"], source["head_repository_id"]} != {repo_id}:
            continue
        run = get(f"repos/{repo}/actions/runs/{source['id']}")
        if (run["status"], run["conclusion"], run["path"]) != ("completed", "success", f".github/workflows/{workflow}"):
            continue
        if tree_of(repo, run["head_sha"], path, get) == tree:
            return run["html_url"]
    return None


def main(workflow, name, path=None):
    try:
        tree = subprocess.run(["git", "rev-parse", "--verify", f"HEAD:{path or ''}"], check=True,
                              stdout=subprocess.PIPE, text=True).stdout.strip()
        repo, repo_id = os.environ["GITHUB_REPOSITORY"], int(os.environ["GITHUB_REPOSITORY_ID"])
        run = passed_run(repo, repo_id, workflow, name, tree, path)
    except Exception as error:  # an odd answer must never skip a test
        print(f"testing again: {error!r}", file=sys.stderr)
        run = None
    print(f"passed before: {run}" if run else "no earlier run proves this content", file=sys.stderr)
    print("true" if run else "false")


if __name__ == "__main__":
    main(*sys.argv[1:])
