import unittest
from unittest.mock import patch

from scripts import retry_macos


class RetryTests(unittest.TestCase):
    def setUp(self):
        self.run_info = {
            "id": 10, "run_attempt": 1, "event": "push", "status": "completed",
            "conclusion": "failure", "head_branch": "v2", "head_sha": "abc",
            "head_repository": {"owner": {"login": "sample"}},
        }
        self.job = {
            "id": 20, "name": "macOS (arm64)", "conclusion": "cancelled",
            "runner_id": 0, "steps": [], "check_run_url": "https://example.org/check-runs/30",
        }
        self.responses = {
            "actions/runs/10/attempts/1/jobs?per_page=100": {"jobs": [self.job]},
            "actions/runs/10/attempts/2/jobs?per_page=100": {"jobs": [self.job]},
            "check-runs/30/annotations": [{"message": retry_macos.NOT_ACQUIRED}],
            "actions/runs/10": self.run_info,
            "branches/v2": {"commit": {"sha": "abc"}},
        }
        mock = patch.object(retry_macos, "get", side_effect=self.responses.__getitem__)
        self.get = mock.start()
        self.addCleanup(mock.stop)

    def test_retries_only_first_two_attempts(self):
        for attempt, expected in [(1, 20), (2, 20), (3, None)]:
            self.run_info["run_attempt"] = attempt
            self.assertEqual(retry_macos.retry_job(self.run_info), expected)

    def test_retries_an_unassigned_intel_runner(self):
        self.job["name"] = "macOS (x86_64)"
        self.assertEqual(retry_macos.retry_job(self.run_info), 20)

    def test_no_retry_for_other_cancellations_or_failures(self):
        for changes in ({"name": "Linux"}, {"steps": [{}]}, {"runner_id": 5}, {"conclusion": "failure"}):
            with self.subTest(changes=changes), patch.dict(self.job, changes):
                self.assertIsNone(retry_macos.retry_job(self.run_info))
        self.responses["check-runs/30/annotations"] = [{"message": "Due to capacity constraints"}]
        self.assertIsNone(retry_macos.retry_job(self.run_info))

    def test_superseded_commit_or_attempt(self):
        self.assertIsNone(retry_macos.retry_job(dict(self.run_info, run_attempt=2)))
        self.responses["branches/v2"]["commit"]["sha"] = "new"
        self.assertIsNone(retry_macos.retry_job(self.run_info))

    def test_open_pull_request_must_still_point_to_commit(self):
        self.run_info["event"] = "pull_request"
        pulls = [{"head": {"sha": "abc"}}]
        self.responses["pulls?state=open&head=sample%3Av2"] = pulls
        self.assertEqual(retry_macos.retry_job(self.run_info), 20)
        pulls.clear()
        self.assertIsNone(retry_macos.retry_job(self.run_info))

    def test_manual_cancellation(self):
        self.assertIsNone(retry_macos.retry_job(dict(self.run_info, conclusion="cancelled")))
        self.get.assert_not_called()
