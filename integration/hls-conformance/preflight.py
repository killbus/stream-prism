#!/usr/bin/env python3
"""Fail-closed real-media and Core E2E release preflight."""

from __future__ import annotations

import argparse
import contextlib
import gzip
import hashlib
import http.client
import io
import json
import os
import shutil
import signal
import subprocess
import tarfile
import time
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Iterator
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

RPC_SCHEMA = "sha256:4cd4aec93627442b5fabe3c255ce2e1f7cd9e4c48e9c28627b2e222da8e1e7e7"
HLS_MEDIA_TYPE = "application/vnd.apple.mpegurl"
REQUIRED_EVIDENCE = [
    "reference-presenter.tar.gz",
    "trusted-capabilities.json",
    "conformance-record.json",
    "conformance-report.json",
    "presenter-identity.json",
    "deployment.yaml",
    "preflight-manifest.json",
    "preflight-summary.json",
]


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, file_pointer, code, message, headers, new_url):
        return None


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return f"sha256:{digest.hexdigest()}"


def canonical(value: Any) -> bytes:
    return (json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n").encode()


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(canonical(value))


def utc_now() -> datetime:
    return datetime.now(timezone.utc)


def timestamp(value: datetime) -> str:
    return value.isoformat(timespec="milliseconds").replace("+00:00", "Z")


def parse_timestamp(value: str) -> datetime:
    return datetime.fromisoformat(value.replace("Z", "+00:00"))


def require_sha(value: str) -> None:
    if len(value) != 40 or any(character not in "0123456789abcdef" for character in value):
        raise SystemExit("candidate SHA must be a full lowercase 40-character Git commit")


def verify_lock(args: argparse.Namespace) -> None:
    lock = json.loads(Path(args.lock).read_text())
    required = {"schema", "version", "platform", "url", "sha256", "ffmpeg", "ffprobe"}
    if set(lock) != required or lock["schema"] != "stream-prism-ffmpeg-lock/1":
        raise SystemExit("ffmpeg lock shape is invalid")
    if lock["platform"] != "linux-x86_64" or not lock["url"].startswith("https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-"):
        raise SystemExit("ffmpeg lock source is not immutable and allowlisted")
    if len(lock["sha256"]) != 64 or any(character not in "0123456789abcdef" for character in lock["sha256"]):
        raise SystemExit("ffmpeg lock digest is invalid")
    print(json.dumps(lock, sort_keys=True))


def acquire_tooling(args: argparse.Namespace) -> None:
    lock_path = Path(args.lock).resolve(strict=True)
    lock = json.loads(lock_path.read_text())
    verify_lock(argparse.Namespace(lock=str(lock_path)))
    cache = Path(args.cache).resolve()
    cache.mkdir(parents=True, exist_ok=True)
    archive = cache / Path(urllib.parse.urlsplit(lock["url"]).path).name
    if not archive.exists() or sha256(archive) != f"sha256:{lock['sha256']}":
        partial = cache / f"{archive.name}.partial"
        with urllib.request.urlopen(lock["url"], timeout=60) as response, partial.open("wb") as output:
            shutil.copyfileobj(response, output)
        if sha256(partial) != f"sha256:{lock['sha256']}":
            partial.unlink(missing_ok=True)
            raise SystemExit("downloaded ffmpeg archive digest mismatch")
        os.replace(partial, archive)
    install = cache / lock["version"]
    if not install.exists():
        temporary = cache / f"{lock['version']}.extracting"
        shutil.rmtree(temporary, ignore_errors=True)
        temporary.mkdir()
        with tarfile.open(archive, "r:xz") as source:
            for member in source.getmembers():
                if member.islnk() or member.issym() or Path(member.name).is_absolute() or ".." in Path(member.name).parts:
                    raise SystemExit("unsafe ffmpeg archive member")
            source.extractall(temporary, filter="data")
        roots = [path for path in temporary.iterdir() if path.is_dir()]
        if len(roots) != 1:
            raise SystemExit("unexpected ffmpeg archive layout")
        os.replace(roots[0], install)
        temporary.rmdir()
    ffmpeg = install / lock["ffmpeg"]
    ffprobe = install / lock["ffprobe"]
    if not ffmpeg.is_file() or not ffprobe.is_file():
        raise SystemExit("locked ffmpeg executables are missing")
    print(json.dumps({"ffmpeg": str(ffmpeg), "ffprobe": str(ffprobe), "archive_digest": sha256(archive)}, sort_keys=True))


def deterministic_tar(output: Path, files: list[tuple[Path, str, int]]) -> None:
    output.parent.mkdir(parents=True, exist_ok=True)
    with (
        output.open("wb") as raw,
        gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as zipped,
        tarfile.open(fileobj=zipped, mode="w", format=tarfile.PAX_FORMAT) as archive,
    ):
        for source, name, mode in sorted(files, key=lambda entry: entry[1]):
            data = source.read_bytes()
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = mode
            info.uid = info.gid = 0
            info.uname = info.gname = "root"
            info.mtime = 0
            archive.addfile(info, io.BytesIO(data))


def package(args: argparse.Namespace) -> None:
    source = Path(args.source).resolve(strict=True)
    output = Path(args.output).resolve()
    deterministic_tar(output, [(source, "reference_presenter.py", 0o755)])
    if args.suite_output:
        suite_output = Path(args.suite_output).resolve()
        base = source.parent
        deterministic_tar(
            suite_output,
            [
                (base / "preflight.py", "preflight.py", 0o755),
                (base / "ffmpeg.lock.json", "ffmpeg.lock.json", 0o644),
                (base / "README.md", "README.md", 0o644),
            ],
        )
        print(json.dumps({"presenter": sha256(output), "suite": sha256(suite_output)}, sort_keys=True))
    else:
        print(json.dumps({"presenter": sha256(output)}, sort_keys=True))


def generate_fixtures(args: argparse.Namespace) -> None:
    root = Path(args.work_root).resolve()
    fixtures = root / "fixtures"
    fixtures.mkdir(parents=True, exist_ok=True)
    ffmpeg = str(Path(args.ffmpeg).resolve(strict=True))
    commands = [
        [ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25", "-t", "12", "-an", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "50", "-keyint_min", "50", "-sc_threshold", "0", str(fixtures / "video.mp4")],
        [ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=1000:sample_rate=48000", "-t", "12", "-vn", "-c:a", "aac", "-b:a", "96k", str(fixtures / "audio.m4a")],
    ]
    for command in commands:
        subprocess.run(command, check=True, timeout=45)
    print(json.dumps({"video": sha256(fixtures / "video.mp4"), "audio": sha256(fixtures / "audio.m4a")}, sort_keys=True))


def request(method: str, url: str, body: bytes | None = None, headers: dict[str, str] | None = None, follow: bool = True) -> tuple[int, dict[str, str], bytes]:
    opener = urllib.request.build_opener() if follow else urllib.request.build_opener(NoRedirect)
    req = urllib.request.Request(url, data=body, headers=headers or {}, method=method)
    try:
        with opener.open(req, timeout=15) as response:
            return response.status, {key.lower(): value for key, value in response.headers.items()}, response.read()
    except urllib.error.HTTPError as error:
        return error.code, {key.lower(): value for key, value in error.headers.items()}, error.read()


def wait_http(url: str, expected: int = 200, timeout: int = 30) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            status, _, _ = request("GET", url)
            if status == expected:
                return
        except (OSError, urllib.error.URLError):
            pass
        time.sleep(0.2)
    raise SystemExit(f"service did not become ready: {url}")


@contextlib.contextmanager
def service(command: list[str], log: Path, environment: dict[str, str] | None = None) -> Iterator[subprocess.Popen[bytes]]:
    log.parent.mkdir(parents=True, exist_ok=True)
    with log.open("wb") as output:
        process = subprocess.Popen(command, stdout=output, stderr=subprocess.STDOUT, env=environment, start_new_session=True)
        try:
            yield process
            if process.poll() not in (None, 0):
                raise SystemExit(f"service exited unexpectedly; inspect {log}")
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=5)


def direct_body(origin: str, identity: dict[str, Any]) -> bytes:
    expiry = timestamp(utc_now() + timedelta(seconds=7500))
    value = {
        "protocol": "present-rpc/2", "schema_fingerprint": RPC_SCHEMA,
        "implementation_id": identity["implementation_id"], "implementation_revision": identity["implementation_revision"],
        "request_id": "direct-conformance", "deadline_unix_ms": int((utc_now() + timedelta(seconds=30)).timestamp() * 1000),
        "asset": {"resolution_id": "fixture-split-av", "revision": "sha256:" + "5" * 64, "auth_scope_digest": "sha256:" + "4" * 64, "representations": [
            {"id": "video", "source": {"url": f"{origin}/fixture/video.mp4", "headers": {}, "source_origin": origin, "allowed_recipient": origin}, "media_type": "video/mp4", "streams": [{"type": "video", "codec": "h264"}], "capabilities": {"duration": "finite", "random_access": "supported", "reconnect": "supported", "direct_delivery": "unsupported", "stable_lifetime": {"until": expiry}}, "evidence_digest": "sha256:" + "6" * 64},
            {"id": "audio", "source": {"url": f"{origin}/fixture/audio.m4a", "headers": {}, "source_origin": origin, "allowed_recipient": origin}, "media_type": "audio/mp4", "streams": [{"type": "audio", "codec": "aac"}], "capabilities": {"duration": "finite", "random_access": "supported", "reconnect": "supported", "direct_delivery": "unsupported", "stable_lifetime": {"until": expiry}}, "evidence_digest": "sha256:" + "7" * 64},
        ]},
        "requirements": {"accepted_media_types": [HLS_MEDIA_TYPE], "finite": "required", "random_access": "required", "reconnect": "required", "minimum_lifetime_seconds": 3600},
    }
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def playlist(url: str) -> tuple[str, list[str], float]:
    status, headers, data = request("GET", url)
    if status != 200 or headers.get("content-type", "").split(";", 1)[0] != HLS_MEDIA_TYPE:
        raise SystemExit("playlist GET MIME/status assertion failed")
    status_head, head_headers, head_body = request("HEAD", url)
    if status_head != 200 or head_body or int(head_headers.get("content-length", "-1")) != len(data):
        raise SystemExit("playlist HEAD assertion failed")
    text = data.decode("utf-8")
    lines = text.splitlines()
    if (
        not text.startswith("#EXTM3U")
        or text.count("#EXT-X-PLAYLIST-TYPE:VOD") != 1
        or text.count("#EXT-X-ENDLIST") != 1
        or not lines
        or lines[-1] != "#EXT-X-ENDLIST"
    ):
        raise SystemExit("finite VOD playlist assertion failed")
    segments = [line for line in lines if line and not line.startswith("#")]
    if len(segments) < 5 or any(urllib.parse.urlsplit(segment).scheme or segment.startswith("/") or ".." in Path(segment).parts for segment in segments):
        raise SystemExit("playlist segment set assertion failed")
    duration = sum(float(line.split(":", 1)[1].split(",", 1)[0]) for line in text.splitlines() if line.startswith("#EXTINF:"))
    return hashlib.sha256(data).hexdigest(), segments, duration


def verify_file(url: str, media_type: str) -> str:
    status, headers, data = request("GET", url)
    status_head, head_headers, head_body = request("HEAD", url)
    if status != 200 or status_head != 200 or head_body or not data:
        raise SystemExit(f"GET/HEAD assertion failed for {url}")
    if headers.get("content-type", "").split(";", 1)[0] != media_type or int(head_headers.get("content-length", "-1")) != len(data):
        raise SystemExit(f"MIME/length assertion failed for {url}")
    _, _, repeated = request("GET", url)
    if hashlib.sha256(data).digest() != hashlib.sha256(repeated).digest():
        raise SystemExit(f"repeated retrieval changed bytes for {url}")
    return hashlib.sha256(data).hexdigest()


def disconnect_reconnect(url: str) -> str:
    parsed = urllib.parse.urlsplit(url)
    connection = http.client.HTTPConnection(parsed.hostname, parsed.port, timeout=5)
    target = parsed.path + ("?slow=1" if not parsed.query else f"?{parsed.query}&slow=1")
    connection.request("GET", target)
    response = connection.getresponse()
    partial = response.read(1024)
    if response.status != 200 or not partial:
        raise SystemExit("partial transfer could not be established")
    connection.close()
    _, _, complete = request("GET", url)
    if len(complete) <= len(partial):
        raise SystemExit("reconnected transfer was not complete")
    return hashlib.sha256(complete).hexdigest()


def validate_hls(url: str, ffmpeg: Path, ffprobe: Path) -> dict[str, Any]:
    playlist_digest, segments, duration = playlist(url)
    middle = urllib.parse.urljoin(url, segments[len(segments) // 2])
    end = urllib.parse.urljoin(url, segments[-1])
    middle_digest = verify_file(middle, "video/mp2t")
    end_digest = verify_file(end, "video/mp2t")
    for segment in [middle, end]:
        subprocess.run([str(ffprobe), "-v", "error", "-show_entries", "stream=codec_type", "-of", "json", segment], check=True, capture_output=True, timeout=15)
    for seek in [duration / 2, max(duration - 1, 0)]:
        subprocess.run([str(ffmpeg), "-nostdin", "-hide_banner", "-loglevel", "error", "-ss", f"{seek:.3f}", "-i", url, "-t", "0.5", "-f", "null", "-"], check=True, timeout=20)
    reconnect_digest = disconnect_reconnect(middle)
    if reconnect_digest != middle_digest:
        raise SystemExit("disconnect/reconnect bytes differ")
    return {"playlist_sha256": playlist_digest, "segment_count": len(segments), "duration_seconds": duration, "middle_sha256": middle_digest, "end_sha256": end_digest, "reconnect_sha256": reconnect_digest}


def direct(args: argparse.Namespace) -> None:
    require_sha(args.candidate_sha)
    root = Path(args.work_root).resolve(strict=True)
    output = Path(args.output).resolve()
    origin = f"http://{args.bind}"
    start = utc_now()
    command = [args.python, str(Path(args.presenter).resolve(strict=True)), "--bind", args.bind, "--work-root", str(root / "direct-service"), "--fixtures", str(root / "fixtures"), "--ffmpeg", str(Path(args.ffmpeg).resolve(strict=True)), "--ffprobe", str(Path(args.ffprobe).resolve(strict=True))]
    (root / "direct-service").mkdir(exist_ok=True)
    with service(command, root / "direct-presenter.log"):
        wait_http(f"{origin}/healthz")
        expected_identity = {
            "implementation_id": "presenter.reference.hls",
            "implementation_revision": f"0.2.0+git.{args.candidate_sha}",
        }
        body = direct_body(origin, expected_identity)
        headers = {"Content-Type": "application/json", "Idempotency-Key": "direct-suite-key"}
        status, response_headers, response_body = request("POST", f"{origin}/v2/present", body, headers)
        value = json.loads(response_body)
        presentation = value.get("presentation", {})
        if status != 200 or response_headers.get("content-type", "").split(";", 1)[0] != "application/json" or value.get("protocol") != "present-rpc/2" or presentation.get("media_type") != HLS_MEDIA_TYPE:
            raise SystemExit("direct RPC success contract failed")
        guarantees = presentation.get("guarantees", {})
        if [guarantees.get(name) for name in ["finite", "random_access", "reconnect"]] != [True, True, True] or guarantees.get("stable_lifetime", {}).get("until") != presentation.get("expires_at"):
            raise SystemExit("direct RPC guarantees failed")
        remaining = (parse_timestamp(presentation["expires_at"]) - utc_now()).total_seconds()
        if remaining < 3630:
            raise SystemExit("advertised stable lifetime is too short")
        media = validate_hls(presentation["url"], Path(args.ffmpeg), Path(args.ffprobe))
        before = json.loads(request("GET", f"{origin}/debug/stats")[2])["ffmpeg_runs"]
        repeat_status, _, repeat_body = request("POST", f"{origin}/v2/present", body, headers)
        after = json.loads(request("GET", f"{origin}/debug/stats")[2])["ffmpeg_runs"]
        if repeat_status != 200 or json.loads(repeat_body)["presentation"]["url"] != presentation["url"] or before != after:
            raise SystemExit("idempotent replay assertion failed")
        changed = json.loads(body)
        changed["request_id"] = "idempotency-conflict"
        conflict, _, _ = request("POST", f"{origin}/v2/present", json.dumps(changed, sort_keys=True, separators=(",", ":")).encode(), headers)
        if conflict != 409:
            raise SystemExit("idempotency conflict assertion failed")
        verify_file(presentation["url"], HLS_MEDIA_TYPE)
    report = {
        "schema": "stream-prism-hls-conformance-report/1", "status": "pass", "candidate_sha": args.candidate_sha,
        "implementation_revision": f"0.2.0+git.{args.candidate_sha}", "presenter_artifact_digest": sha256(Path(args.presenter_artifact)),
        "conformance_suite_digest": sha256(Path(args.suite_artifact)), "ffmpeg_archive_digest": f"sha256:{args.ffmpeg_archive_sha256}",
        "ffmpeg_version": subprocess.run([args.ffmpeg, "-version"], check=True, capture_output=True, text=True, timeout=10).stdout.splitlines()[0],
        "fixtures": {"video": sha256(root / "fixtures/video.mp4"), "audio": sha256(root / "fixtures/audio.m4a")},
        "started_at": timestamp(start), "completed_at": timestamp(utc_now()),
        "assertions": [
            {"id": "rpc-request-split-av", "status": "pass"}, {"id": "rpc-success-contract", "status": "pass"},
            {"id": "lifetime-minimum", "status": "pass", "remaining_seconds": int(remaining)},
            {"id": "vod-playlist", "status": "pass", **media}, {"id": "mime-head-get", "status": "pass"},
            {"id": "middle-seek", "status": "pass"}, {"id": "end-seek", "status": "pass"},
            {"id": "disconnect-reconnect", "status": "pass"}, {"id": "idempotency", "status": "pass"},
        ],
    }
    write_json(output, report)
    print(json.dumps({"report": str(output), "digest": sha256(output)}, sort_keys=True))


def core_e2e(args: argparse.Namespace) -> None:
    require_sha(args.candidate_sha)
    root = Path(args.work_root).resolve(strict=True)
    identity = Path(args.identity).resolve(strict=True)
    origin = f"http://{args.presenter_bind}"
    presenter_root = root / "core-service"
    presenter_root.mkdir(exist_ok=True)
    presenter_command = [args.python, str(Path(args.presenter).resolve(strict=True)), "--bind", args.presenter_bind, "--work-root", str(presenter_root), "--fixtures", str(root / "fixtures"), "--ffmpeg", str(Path(args.ffmpeg).resolve(strict=True)), "--ffprobe", str(Path(args.ffprobe).resolve(strict=True)), "--identity", str(identity), "--bearer-token", args.bearer_token]
    core_environment = os.environ.copy()
    core_environment[args.secret_name] = args.bearer_token
    core_environment["WEB_HOST"] = args.core_bind.rsplit(":", 1)[0]
    core_environment["WEB_PORT"] = args.core_bind.rsplit(":", 1)[1]
    core_origin = f"http://{args.core_bind}"
    core_command = [str(Path(args.core_binary).resolve(strict=True)), "--config", str(Path(args.config).resolve(strict=True))]
    results = []
    retained_playlists = []
    with service(presenter_command, root / "core-presenter.log"):
        wait_http(f"{origin}/healthz")
        with service(core_command, root / "core.log", core_environment):
            wait_http(f"{core_origin}/health/ready")
            for iteration in range(1, 3):
                body = canonical({"resource": {"url": "https://fixture.invalid/watch?v=split"}, "preset": "media-server"})
                status, _headers, payload = request("POST", f"{core_origin}/v2/present", body, {"Content-Type": "application/json"})
                value = json.loads(payload)
                if status != 200 or value.get("media_type") != HLS_MEDIA_TYPE:
                    raise SystemExit(f"Core metadata flow failed on iteration {iteration}: {status} {value}")
                remaining = (parse_timestamp(value["expires_at"]) - utc_now()).total_seconds()
                if remaining < 3600:
                    raise SystemExit("Core returned insufficient lifetime")
                media = validate_hls(value["url"], Path(args.ffmpeg), Path(args.ffprobe))
                retained_playlists.append(value["url"])
                redirect_status, redirect_headers, redirect_body = request("GET", f"{core_origin}/v2/play/https/fixture.invalid/watch?v=split", follow=False)
                location = redirect_headers.get("location", "")
                if redirect_status != 307 or redirect_body or redirect_headers.get("cache-control") != "no-store, private" or not location.startswith(f"{origin}/sessions/"):
                    raise SystemExit("Core 307 flow failed")
                verify_file(location, HLS_MEDIA_TYPE)
                retained_playlists.append(location)
                results.append({"iteration": iteration, "metadata_url_origin": origin, "redirect_url_origin": origin, "remaining_lifetime_seconds": int(remaining), "media": media, "status": "pass"})
            for retained_url in retained_playlists:
                verify_file(retained_url, HLS_MEDIA_TYPE)
            stats = json.loads(request("GET", f"{origin}/debug/stats")[2])
            if stats != {"ffmpeg_runs": 4, "sessions": 4}:
                raise SystemExit(f"unexpected presenter state after two E2E iterations: {stats}")
    release_assets = Path(args.release_assets_dir).resolve(strict=True)
    package_pairs = []
    for checksum in sorted(release_assets.glob("*.sha256")):
        archive_name = checksum.name.removesuffix(".sha256")
        archive = release_assets / archive_name
        if not archive.is_file():
            raise SystemExit(f"release archive missing for {checksum.name}")
        package_pairs.append(
            {
                "archive": archive.name,
                "archive_digest": sha256(archive),
                "checksum": checksum.name,
                "checksum_digest": sha256(checksum),
            }
        )
    if len(package_pairs) != 5:
        raise SystemExit("exactly five preflight package/checksum pairs are required")
    summary = {
        "schema": "stream-prism-release-preflight/1", "status": "pass", "candidate_sha": args.candidate_sha,
        "core_artifact_digest": sha256(Path(args.core_binary)), "presenter_artifact_digest": sha256(Path(args.presenter_artifact)),
        "trusted_bundle_digest": sha256(Path(args.trusted_bundle)), "conformance_record_digest": json.loads(Path(args.record).read_text())["record_digest"],
        "conformance_report_digest": sha256(Path(args.report)), "release_packages": package_pairs,
        "iterations": results,
    }
    write_json(Path(args.output), summary)
    print(json.dumps({"summary": args.output, "digest": sha256(Path(args.output))}, sort_keys=True))


def seal_evidence(args: argparse.Namespace) -> None:
    require_sha(args.candidate_sha)
    directory = Path(args.directory).resolve(strict=True)
    for name in REQUIRED_EVIDENCE:
        if not (directory / name).is_file():
            raise SystemExit(f"missing release evidence: {name}")
    documents = {
        name: json.loads((directory / name).read_text())
        for name in ["conformance-report.json", "preflight-manifest.json", "preflight-summary.json"]
    }
    for name, value in documents.items():
        if value.get("candidate_sha") != args.candidate_sha or value.get("status") not in {None, "pass"}:
            raise SystemExit(f"evidence is not passing and SHA-bound: {name}")
    report = documents["conformance-report.json"]
    manifest = documents["preflight-manifest.json"]
    summary = documents["preflight-summary.json"]
    record = json.loads((directory / "conformance-record.json").read_text())
    identity = json.loads((directory / "presenter-identity.json").read_text())
    bundle = json.loads((directory / "trusted-capabilities.json").read_text())
    expected_revision = f"0.2.0+git.{args.candidate_sha}"
    presenter_descriptors = [
        descriptor
        for descriptor in bundle.get("descriptors", [])
        if descriptor.get("port") == "present"
        and descriptor.get("common", {}).get("implementation_id") == "presenter.reference.hls"
    ]
    if len(presenter_descriptors) != 1:
        raise SystemExit("trusted bundle must contain the exact reference Presenter descriptor")
    descriptor = presenter_descriptors[0]
    expected_assertions = {
        "rpc-request-split-av",
        "rpc-success-contract",
        "lifetime-minimum",
        "vod-playlist",
        "mime-head-get",
        "middle-seek",
        "end-seek",
        "disconnect-reconnect",
        "idempotency",
    }
    assertions = report.get("assertions", [])
    if (
        {assertion.get("id") for assertion in assertions} != expected_assertions
        or any(assertion.get("status") != "pass" for assertion in assertions)
        or [iteration.get("iteration") for iteration in summary.get("iterations", [])] != [1, 2]
        or any(iteration.get("status") != "pass" for iteration in summary.get("iterations", []))
        or len(summary.get("release_packages", [])) != 5
        or descriptor.get("input_contract", {}).get("minimum_representations") != 1
        or descriptor.get("input_contract", {}).get("maximum_representations") != 16
    ):
        raise SystemExit("release evidence does not cover the frozen conformance scope")
    artifact_digest = sha256(directory / "reference-presenter.tar.gz")
    report_digest = sha256(directory / "conformance-report.json")
    bundle_digest = sha256(directory / "trusted-capabilities.json")
    if not (
        report.get("implementation_revision") == expected_revision
        == record.get("revision")
        == identity.get("implementation_revision")
        == descriptor["common"].get("revision")
        and report.get("presenter_artifact_digest") == artifact_digest
        == record.get("artifact_digest")
        == identity.get("artifact_digest")
        == descriptor["common"].get("artifact_digest")
        and report.get("conformance_suite_digest") == manifest.get("conformance_suite_digest")
        == record.get("conformance_suite_digest")
        and manifest.get("conformance_report_digest") == report_digest
        == summary.get("conformance_report_digest")
        and manifest.get("trusted_bundle_digest") == bundle_digest
        == summary.get("trusted_bundle_digest")
        and manifest.get("conformance_record_digest") == record.get("record_digest")
        == identity.get("conformance_record_digest")
        == descriptor["common"].get("conformance_record_digest")
        == summary.get("conformance_record_digest")
        and manifest.get("core_artifact_digest") == summary.get("core_artifact_digest")
    ):
        raise SystemExit("release evidence digest/revision links are inconsistent")
    lines = [f"{sha256(directory / name).split(':', 1)[1]}  {name}" for name in REQUIRED_EVIDENCE]
    (directory / "SHA256SUMS").write_text("\n".join(lines) + "\n", encoding="ascii")
    for line in lines:
        digest, name = line.split("  ", 1)
        if sha256(directory / name) != f"sha256:{digest}":
            raise SystemExit(f"evidence checksum mismatch: {name}")
    print(json.dumps({"files": REQUIRED_EVIDENCE + ["SHA256SUMS"], "status": "verified"}, sort_keys=True))


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser()
    commands = root.add_subparsers(dest="command", required=True)
    command = commands.add_parser("verify-lock")
    command.add_argument("--lock", required=True)
    command.set_defaults(function=verify_lock)
    command = commands.add_parser("acquire-tooling")
    command.add_argument("--lock", required=True)
    command.add_argument("--cache", required=True)
    command.set_defaults(function=acquire_tooling)
    command = commands.add_parser("package")
    command.add_argument("--source", required=True)
    command.add_argument("--output", required=True)
    command.add_argument("--suite-output")
    command.set_defaults(function=package)
    command = commands.add_parser("generate-fixtures")
    command.add_argument("--work-root", required=True)
    command.add_argument("--ffmpeg", required=True)
    command.set_defaults(function=generate_fixtures)
    command = commands.add_parser("direct")
    for name in ["candidate-sha", "work-root", "presenter", "presenter-artifact", "suite-artifact", "ffmpeg", "ffprobe", "ffmpeg-archive-sha256", "output"]:
        command.add_argument(f"--{name}", required=True)
    command.add_argument("--bind", default="127.0.0.1:18081")
    command.add_argument("--python", default="python3")
    command.set_defaults(function=direct)
    command = commands.add_parser("core-e2e")
    for name in ["candidate-sha", "work-root", "presenter", "presenter-artifact", "ffmpeg", "ffprobe", "identity", "core-binary", "config", "trusted-bundle", "record", "report", "release-assets-dir", "output"]:
        command.add_argument(f"--{name}", required=True)
    command.add_argument("--presenter-bind", default="127.0.0.1:18081")
    command.add_argument("--core-bind", default="127.0.0.1:18080")
    command.add_argument("--secret-name", default="PREFLIGHT_PRESENTER_TOKEN")
    command.add_argument("--bearer-token", default="preflight-only-token")
    command.add_argument("--python", default="python3")
    command.set_defaults(function=core_e2e)
    command = commands.add_parser("seal-evidence")
    command.add_argument("--directory", required=True)
    command.add_argument("--candidate-sha", required=True)
    command.set_defaults(function=seal_evidence)
    return root


if __name__ == "__main__":
    arguments = parser().parse_args()
    arguments.function(arguments)
