import unittest

from already_tested import passed_run

NAME = "app-tested-T"


def answers(**changes):
    """GitHub's answers for one run that passed on the same content, with `changes` applied."""
    at = {"name": NAME, "expired": False, "repository_id": 1, "head_repository_id": 1, "status": "completed",
          "conclusion": "success", "path": ".github/workflows/ci.yml", "tree": "T", "site": "S"} | changes
    replies = {
        f"repos/o/r/actions/artifacts?name={NAME}&per_page=100": {"artifacts": [{
            "name": at["name"], "expired": at["expired"], "workflow_run": {
                "id": 7, "repository_id": at["repository_id"], "head_repository_id": at["head_repository_id"]}}]},
        "repos/o/r/actions/runs/7": {
            "status": at["status"], "conclusion": at["conclusion"], "path": at["path"], "head_sha": "C", "html_url": "run"},
        "repos/o/r/git/commits/C": {"tree": {"sha": at["tree"]}},
        f"repos/o/r/git/trees/{at['tree']}": {"tree": [{"path": "site", "sha": at["site"]}]},
    }
    return replies.__getitem__


class AlreadyTested(unittest.TestCase):
    def found(self, want="T", at=None, **changes):
        return passed_run("o/r", 1, "ci.yml", NAME, want, at, answers(**changes))

    def test_the_same_content_passed(self):
        self.assertEqual(self.found(), "run")
        self.assertEqual(self.found("S", "site", tree="other"), "run")

    def test_anything_else_is_tested_again(self):
        for change in (
            {"name": "app-tested-other"}, {"expired": True}, {"head_repository_id": 2}, {"status": "in_progress"},
            {"conclusion": "failure"}, {"conclusion": "cancelled"}, {"conclusion": None},
            {"path": ".github/workflows/site.yml"},
        ):
            self.assertIsNone(self.found(**change), change)
        self.assertIsNone(self.found("another tree"))
        self.assertIsNone(self.found("another site", "site"))


if __name__ == "__main__":
    unittest.main()
