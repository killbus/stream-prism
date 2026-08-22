#!/usr/bin/env python3
"""Verify exact-SHA GitHub gates and retrieve preflighted release assets."""

from __future__ import annotations

import argparse
import io
import json
import os
import random
import shutil
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path
from typing import Any

RETRYABLE = {429, 500, 502, 503, 504}


class StripAuthorizationRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, file_pointer, code, message, headers, new_url):
        redirected = super().redirect_request(request, file_pointer, code, message, headers, new_url)
        if redirected is not None:
            source = urllib.parse.urlsplit(request.full_url)
            target = urllib.parse.urlsplit(new_url)
            if (source.scheme, source.netloc) != (target.scheme, target.netloc):
                redirected.remove_header("Authorization")
        return redirected


class GitHub:
    def __init__(self, repository: str, token: str):
        self.repository = repository
        self.token = token

    def request(self, path: str, accept: str = "application/vnd.github+json") -> bytes:
        url = f"https://api.github.com/repos/{self.repository}/{path.lstrip('/')}"
        started = time.monotonic()
        opener = urllib.request.build_opener(StripAuthorizationRedirect)
        for attempt in range(5):
            request = urllib.request.Request(
                url,
                headers={
                    "Accept": accept,
                    "Authorization": f"Bearer {self.token}",
                    "X-GitHub-Api-Version": "2022-11-28",
                    "User-Agent": "stream-prism-release-gate/0.2.0",
                },
            )
            try:
                with opener.open(request, timeout=20) as response:
                    return response.read()
            except urllib.error.HTTPError as error:
                retry = error.code in RETRYABLE
                delay = min(float(error.headers.get("Retry-After", "0") or 0), 20.0)
                if error.code == 403:
                    remaining = error.headers.get("X-RateLimit-Remaining")
                    reset = error.headers.get("X-RateLimit-Reset")
                    if remaining == "0" and reset and int(reset) > int(time.time()):
                        retry = True
                        delay = min(max(int(reset) - time.time(), 0), 20.0)
                    else:
                        retry = False
                if not retry or attempt == 4:
                    raise
                wait = max(delay, 2**attempt + random.random())
                if time.monotonic() - started + wait > 60:
                    raise
                time.sleep(wait)
            except (urllib.error.URLError, TimeoutError, ConnectionError):
                if attempt == 4:
                    raise
                wait = 2**attempt + random.random()
                if time.monotonic() - started + wait > 60:
                    raise
                time.sleep(wait)
        raise RuntimeError("unreachable retry state")

    def json(self, path: str) -> dict[str, Any]:
        return json.loads(self.request(path))

    def successful_run(self, workflow: str, sha: str) -> dict[str, Any]:
        query = urllib.parse.urlencode({"branch": "main", "status": "success", "per_page": 100})
        value = self.json(f"actions/workflows/{urllib.parse.quote(workflow, safe='')}/runs?{query}")
        matches = [
            run
            for run in value.get("workflow_runs", [])
            if run.get("head_sha") == sha
            and run.get("head_branch") == "main"
            and run.get("event") == "push"
            and run.get("conclusion") == "success"
        ]
        if not matches:
            raise SystemExit(f"no successful main push run for {workflow} at {sha}")
        return max(matches, key=lambda run: run["run_number"])


def verify_runs(args: argparse.Namespace) -> None:
    require_sha(args.sha)
    github = GitHub(args.repository, token())
    evidence = {}
    for workflow in args.workflows:
        run = github.successful_run(workflow, args.sha)
        evidence[workflow] = {
            "id": run["id"],
            "head_sha": run["head_sha"],
            "html_url": run["html_url"],
            "conclusion": run["conclusion"],
        }
    output = Path(args.output)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps({"sha": args.sha, "runs": evidence}, indent=2, sort_keys=True) + "\n")
    print(output.read_text(), end="")


def download_assets(args: argparse.Namespace) -> None:
    require_sha(args.sha)
    github = GitHub(args.repository, token())
    run = github.successful_run(args.workflow, args.sha)
    artifacts = github.json(f"actions/runs/{run['id']}/artifacts?per_page=100").get("artifacts", [])
    by_name = {artifact["name"]: artifact for artifact in artifacts if not artifact.get("expired")}
    destination = Path(args.output).resolve()
    if destination.exists():
        if not destination.is_dir():
            raise SystemExit("asset output must be a directory")
        for path in destination.iterdir():
            if path.is_file():
                path.unlink()
            else:
                shutil.rmtree(path)
    else:
        destination.mkdir(parents=True)
    for name in args.names:
        artifact = by_name.get(name)
        if artifact is None:
            raise SystemExit(f"preflight artifact is missing or expired: {name}")
        data = github.request(
            f"actions/artifacts/{artifact['id']}/zip",
            accept="application/vnd.github+json",
        )
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            for member in archive.infolist():
                member_path = Path(member.filename)
                if member.is_dir():
                    continue
                if member_path.is_absolute() or ".." in member_path.parts:
                    raise SystemExit(f"unsafe artifact member: {member.filename}")
                target = destination / member_path.name
                if target.exists():
                    raise SystemExit(f"duplicate preflight asset: {target.name}")
                target.write_bytes(archive.read(member))
    print(json.dumps({"run_id": run["id"], "assets": sorted(path.name for path in destination.iterdir())}, sort_keys=True))


def token() -> str:
    value = os.environ.get("GITHUB_TOKEN", "")
    if not value:
        raise SystemExit("GITHUB_TOKEN is required")
    return value


def require_sha(value: str) -> None:
    if len(value) != 40 or any(character not in "0123456789abcdef" for character in value):
        raise SystemExit("full lowercase commit SHA is required")


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser()
    commands = root.add_subparsers(dest="command", required=True)
    verify = commands.add_parser("verify-runs")
    verify.add_argument("--repository", required=True)
    verify.add_argument("--sha", required=True)
    verify.add_argument("--workflow", dest="workflows", action="append", required=True)
    verify.add_argument("--output", required=True)
    verify.set_defaults(function=verify_runs)
    download = commands.add_parser("download-assets")
    download.add_argument("--repository", required=True)
    download.add_argument("--sha", required=True)
    download.add_argument("--workflow", required=True)
    download.add_argument("--name", dest="names", action="append", required=True)
    download.add_argument("--output", required=True)
    download.set_defaults(function=download_assets)
    return root


if __name__ == "__main__":
    arguments = parser().parse_args()
    arguments.function(arguments)
