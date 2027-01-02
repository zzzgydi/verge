"""Retry a single CI job only when GitHub could not assign a Mac."""

import json
import os
from pathlib import Path
import subprocess
from urllib.parse import quote, urlencode


NOT_ACQUIRED = "The job was not acquired by Runner of type hosted even after multiple attempts"


def get(path):
    endpoint = f"repos/{os.environ['GITHUB_REPOSITORY']}/{path}"
    return json.loads(subprocess.check_output(["gh", "api", endpoint]))


def is_current(run):
    branch = run["head_branch"]
    if not branch or not run["head_repository"]:
        return False
    if run["event"] == "pull_request":
        # Fork runs can have an empty workflow_run.pull_requests array.
        owner = run["head_repository"]["owner"]["login"]
        query = urlencode({"state": "open", "head": f"{owner}:{branch}"})
        return any(
            pr["head"]["sha"] == run["head_sha"]
            for pr in get(f"pulls?{query}")
        )
    if run["event"] in ("push", "workflow_dispatch"):
        ref = get(f"branches/{quote(branch, safe='')}")
        return ref["commit"]["sha"] == run["head_sha"]
    return False


def retry_job(run):
    attempt = run["run_attempt"]
    if attempt >= 3 or run["conclusion"] != "failure":
        return None
    path = f"actions/runs/{run['id']}"
    jobs = get(f"{path}/attempts/{attempt}/jobs?per_page=100")["jobs"]
    for job in jobs:
        if (
            job["name"] not in ("macOS (arm64)", "macOS (x86_64)")
            or job["conclusion"] != "cancelled"
            or job["runner_id"]
            or job["steps"] != []
        ):
            continue
        check_id = job["check_run_url"].rsplit("/", 1)[-1]
        annotations = get(f"check-runs/{check_id}/annotations")
        if not any(NOT_ACQUIRED in note["message"] for note in annotations):
            continue

        # A manual rerun or a newer commit may already have superseded this event.
        latest = get(path)
        if latest["run_attempt"] == attempt and latest["status"] == "completed" and is_current(latest):
            return job["id"]
    return None


if __name__ == "__main__":
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    job_id = retry_job(event["workflow_run"])
    if job_id is None:
        print("No unassigned macOS job to retry for the current commit.")
    else:
        print(f"Requesting a new runner for macOS job {job_id}", flush=True)
        subprocess.run([
            "gh", "api", "--method", "POST",
            f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/jobs/{job_id}/rerun",
        ], check=True)
