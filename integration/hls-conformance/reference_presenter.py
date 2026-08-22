#!/usr/bin/env python3
"""Integration-only Present RPC v2 service backed by a real ffmpeg HLS data plane."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

RPC_PROTOCOL = "present-rpc/2"
RPC_PORT = "media.present/1"
RPC_SCHEMA = "sha256:4cd4aec93627442b5fabe3c255ce2e1f7cd9e4c48e9c28627b2e222da8e1e7e7"
MAX_BODY = 2 * 1024 * 1024
MAX_SOURCE = 16 * 1024 * 1024
MAX_SESSIONS = 8
SESSION_RE = re.compile(r"^[a-f0-9]{32}$")


def canonical(value: Any) -> bytes:
    return (json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n").encode()


def timestamp(value: datetime) -> str:
    return value.astimezone(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, file_pointer, code, message, headers, new_url):
        raise urllib.error.HTTPError(request.full_url, code, "redirect disabled", headers, file_pointer)


class State:
    def __init__(self, args: argparse.Namespace):
        self.root = Path(args.work_root).resolve(strict=True)
        if not self.root.is_dir() or str(self.root) in {"/", "/tmp"}:
            raise ValueError("work root must be an explicit non-system directory")
        self.fixtures = Path(args.fixtures).resolve(strict=True)
        self.sessions = self.root / "sessions"
        self.private = self.root / "private"
        self.sessions.mkdir(exist_ok=True)
        self.private.mkdir(exist_ok=True)
        self.ffmpeg = Path(args.ffmpeg).resolve(strict=True)
        self.ffprobe = Path(args.ffprobe).resolve(strict=True)
        self.identity = json.loads(Path(args.identity).read_text()) if args.identity else None
        self.token = args.bearer_token
        self.origin = f"http://{args.bind}"
        self.lock = threading.Lock()
        self.idempotency: dict[str, tuple[str, dict[str, Any]]] = {}
        self.ffmpeg_runs = 0

    def health(self) -> bool:
        return all(path.is_file() for path in [self.ffmpeg, self.ffprobe, self.fixtures / "video.mp4", self.fixtures / "audio.m4a"])

    def package(self, body: bytes, key: str) -> tuple[int, dict[str, Any]]:
        body_digest = hashlib.sha256(body).hexdigest()
        with self.lock:
            previous = self.idempotency.get(key)
            if previous:
                return (200, previous[1]) if previous[0] == body_digest else (409, {"protocol": RPC_PROTOCOL, "code": "idempotency_conflict"})
            if len(self.idempotency) >= MAX_SESSIONS:
                return 429, {"protocol": RPC_PROTOCOL, "code": "overloaded"}
            request = json.loads(body)
            self.validate_request(request)
            session_id = hashlib.sha256((key + body_digest).encode()).hexdigest()[:32]
            private = self.private / session_id
            publish = self.sessions / session_id
            if private.exists() or publish.exists():
                raise ValueError("unexpected session collision")
            private.mkdir()
            try:
                sources = []
                for index, representation in enumerate(request["asset"]["representations"]):
                    source = private / f"source-{index}"
                    self.download(representation["source"], source)
                    sources.append((representation, source))
                video = next(path for representation, path in sources if any(stream["type"] == "video" for stream in representation["streams"]))
                audio = next(path for representation, path in sources if any(stream["type"] == "audio" for stream in representation["streams"]))
                self.assert_stream(video, "video")
                self.assert_stream(audio, "audio")
                output = private / "publish"
                output.mkdir()
                command = [
                    str(self.ffmpeg), "-nostdin", "-hide_banner", "-loglevel", "error", "-y",
                    "-i", str(video), "-i", str(audio), "-map", "0:v:0", "-map", "1:a:0",
                    "-c", "copy", "-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod",
                    "-hls_flags", "independent_segments+temp_file", "-hls_segment_filename",
                    str(output / "segment-%03d.ts"), str(output / "index.m3u8"),
                ]
                subprocess.run(command, check=True, timeout=30)
                self.ffmpeg_runs += 1
                os.replace(output, publish)
                # The trusted descriptor promises at least 7,200 seconds at
                # validation time, so leave a processing/clock margin.
                expiry = datetime.now(timezone.utc) + timedelta(seconds=7500)
                until = timestamp(expiry)
                response = {
                    "protocol": RPC_PROTOCOL,
                    "presentation": {
                        "url": f"{self.origin}/sessions/{session_id}/index.m3u8",
                        "media_type": "application/vnd.apple.mpegurl",
                        "expires_at": until,
                        "guarantees": {
                            "finite": True,
                            "random_access": True,
                            "reconnect": True,
                            "stable_lifetime": {"until": until},
                        },
                    },
                }
                self.idempotency[key] = (body_digest, response)
                return 200, response
            finally:
                shutil.rmtree(private, ignore_errors=True)

    def validate_request(self, value: dict[str, Any]) -> None:
        required = {"protocol", "schema_fingerprint", "implementation_id", "implementation_revision", "request_id", "deadline_unix_ms", "asset", "requirements"}
        if set(value) != required or value["protocol"] != RPC_PROTOCOL or value["schema_fingerprint"] != RPC_SCHEMA:
            raise ValueError("invalid RPC envelope")
        if self.identity:
            for field in ["implementation_id", "implementation_revision"]:
                if value[field] != self.identity[field]:
                    raise ValueError("RPC identity mismatch")
        if value["deadline_unix_ms"] <= int(time.time() * 1000):
            raise TimeoutError("deadline expired")
        representations = value["asset"].get("representations")
        if not isinstance(representations, list) or not (1 <= len(representations) <= 16):
            raise ValueError("invalid representation count")
        kinds = set()
        for representation in representations:
            source = representation["source"]
            if source["allowed_recipient"] != self.origin or source["source_origin"] != urllib.parse.urlsplit(source["url"]).scheme + "://" + urllib.parse.urlsplit(source["url"]).netloc:
                raise PermissionError("source audience mismatch")
            if not isinstance(source.get("headers"), dict) or len(source["headers"]) > 32:
                raise ValueError("invalid source headers")
            kinds.update(stream.get("type") for stream in representation.get("streams", []))
        if kinds != {"audio", "video"}:
            raise ValueError("split A/V is required")
        requirements = value["requirements"]
        if "application/vnd.apple.mpegurl" not in requirements.get("accepted_media_types", []):
            raise ValueError("HLS is not accepted")
        if any(requirements.get(name) != "required" for name in ["finite", "random_access", "reconnect"]):
            raise ValueError("required HLS guarantees are missing")
        if not 0 <= int(requirements.get("minimum_lifetime_seconds", -1)) <= 7200:
            raise ValueError("lifetime cannot be satisfied")

    def download(self, source: dict[str, Any], destination: Path) -> None:
        request = urllib.request.Request(source["url"], headers=source["headers"])
        opener = urllib.request.build_opener(NoRedirect)
        with opener.open(request, timeout=10) as response, destination.open("wb") as output:
            total = 0
            while True:
                chunk = response.read(64 * 1024)
                if not chunk:
                    break
                total += len(chunk)
                if total > MAX_SOURCE:
                    raise ValueError("source exceeds size limit")
                output.write(chunk)

    def assert_stream(self, path: Path, expected: str) -> None:
        command = [str(self.ffprobe), "-v", "error", "-show_entries", "stream=codec_type", "-of", "json", str(path)]
        result = subprocess.run(command, check=True, capture_output=True, text=True, timeout=10)
        kinds = [stream["codec_type"] for stream in json.loads(result.stdout)["streams"]]
        if expected not in kinds:
            raise ValueError(f"source stream mismatch: expected {expected}, got {kinds}")


class Handler(BaseHTTPRequestHandler):
    server_version = "StreamPrismReferencePresenter/0.2.0"

    @property
    def state(self) -> State:
        return self.server.state  # type: ignore[attr-defined]

    def log_message(self, message: str, *args: object) -> None:
        print(json.dumps({"event": "http", "message": message % args}))

    def do_GET(self) -> None:
        self.route(head=False)

    def do_HEAD(self) -> None:
        self.route(head=True)

    def do_POST(self) -> None:
        path = urllib.parse.urlsplit(self.path).path
        if path == "/fixture/resolve":
            self.fixture_resolve()
        elif path == "/v2/present":
            self.present()
        else:
            self.send_error(404)

    def route(self, head: bool) -> None:
        path = urllib.parse.urlsplit(self.path).path
        if path == "/healthz":
            self.bytes_response(200 if self.state.health() else 503, b"ok\n" if self.state.health() else b"not ready\n", "text/plain", head)
        elif path == "/v2/present/handshake" and self.state.identity:
            self.json_response(200, self.state.identity, head)
        elif path == "/fixture/video.mp4":
            self.file_response(self.state.fixtures / "video.mp4", "video/mp4", head)
        elif path == "/fixture/audio.m4a":
            self.file_response(self.state.fixtures / "audio.m4a", "audio/mp4", head)
        elif path == "/debug/stats":
            self.json_response(200, {"ffmpeg_runs": self.state.ffmpeg_runs, "sessions": len(self.state.idempotency)}, head)
        elif path.startswith("/sessions/"):
            self.session_file(path, head)
        else:
            self.send_error(404)

    def fixture_resolve(self) -> None:
        body = self.read_json()
        expected = {"operation", "url", "format_selector", "no_playlist"}
        if set(body) != expected or body["operation"] != "resolve" or body["url"] != "https://fixture.invalid/watch?v=split" or body["format_selector"] != "bestvideo+bestaudio" or body["no_playlist"] is not True:
            self.json_response(400, {"error": "invalid fixture resolve request"})
            return
        expires = timestamp(datetime.now(timezone.utc) + timedelta(seconds=7500))
        output = {
            "id": "fixture-split-av", "duration": 12.0, "is_live": False,
            "requested_formats": [
                {"format_id": "video", "url": f"{self.state.origin}/fixture/video.mp4", "mime_type": "video/mp4", "ext": "mp4", "vcodec": "h264", "acodec": "none", "protocol": "http", "http_headers": {}, "expires_at": expires, "supports_random_access": True, "supports_reconnect": True},
                {"format_id": "audio", "url": f"{self.state.origin}/fixture/audio.m4a", "mime_type": "audio/mp4", "ext": "m4a", "vcodec": "none", "acodec": "aac", "protocol": "http", "http_headers": {}, "expires_at": expires, "supports_random_access": True, "supports_reconnect": True},
            ],
        }
        self.json_response(200, {"exit_code": 0, "stdout": json.dumps(output, separators=(",", ":")), "stderr": ""})

    def present(self) -> None:
        if self.headers.get_content_type() != "application/json":
            self.json_response(400, {"protocol": RPC_PROTOCOL, "code": "invalid_request"})
            return
        if self.state.token and self.headers.get("Authorization") != f"Bearer {self.state.token}":
            self.json_response(401, {"protocol": RPC_PROTOCOL, "code": "unauthorized"})
            return
        key = self.headers.get("Idempotency-Key", "")
        if not key or len(key) > 256:
            self.json_response(400, {"protocol": RPC_PROTOCOL, "code": "invalid_request"})
            return
        length = int(self.headers.get("Content-Length", "0"))
        if not 0 < length <= MAX_BODY:
            self.json_response(400, {"protocol": RPC_PROTOCOL, "code": "invalid_request"})
            return
        body = self.rfile.read(length)
        try:
            status, response = self.state.package(body, key)
        except TimeoutError:
            status, response = 504, {"protocol": RPC_PROTOCOL, "code": "deadline_exceeded"}
        except PermissionError:
            status, response = 403, {"protocol": RPC_PROTOCOL, "code": "forbidden"}
        except (ValueError, KeyError, TypeError, json.JSONDecodeError):
            status, response = 400, {"protocol": RPC_PROTOCOL, "code": "invalid_request"}
        except subprocess.TimeoutExpired:
            status, response = 504, {"protocol": RPC_PROTOCOL, "code": "deadline_exceeded"}
        except (subprocess.CalledProcessError, OSError, urllib.error.URLError):
            status, response = 502, {"protocol": RPC_PROTOCOL, "code": "upstream_failure"}
        self.json_response(status, response)

    def read_json(self) -> dict[str, Any]:
        length = int(self.headers.get("Content-Length", "0"))
        if not 0 < length <= MAX_BODY:
            raise ValueError("invalid body length")
        value = json.loads(self.rfile.read(length))
        if not isinstance(value, dict):
            raise TypeError("JSON object required")
        return value

    def session_file(self, request_path: str, head: bool) -> None:
        parts = request_path.strip("/").split("/")
        if len(parts) != 3 or parts[0] != "sessions" or not SESSION_RE.fullmatch(parts[1]) or parts[2] not in {"index.m3u8", *[f"segment-{index:03d}.ts" for index in range(100)]}:
            self.send_error(404)
            return
        content_type = "application/vnd.apple.mpegurl" if parts[2].endswith(".m3u8") else "video/mp2t"
        self.file_response(self.state.sessions / parts[1] / parts[2], content_type, head, private=True)

    def file_response(self, path: Path, content_type: str, head: bool, private: bool = False) -> None:
        if not path.is_file():
            self.send_error(404)
            return
        size = path.stat().st_size
        start, end, status = 0, size - 1, 200
        range_header = self.headers.get("Range")
        if range_header:
            match = re.fullmatch(r"bytes=(\d+)-(\d*)", range_header)
            if not match:
                self.send_error(416)
                return
            start = int(match.group(1))
            end = int(match.group(2)) if match.group(2) else size - 1
            if start > end or end >= size:
                self.send_error(416)
                return
            status = 206
        length = end - start + 1
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(length))
        self.send_header("Accept-Ranges", "bytes")
        if status == 206:
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        if private:
            self.send_header("Cache-Control", "no-store, private")
        self.end_headers()
        if head:
            return
        slow = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query).get("slow") == ["1"]
        with path.open("rb") as source:
            source.seek(start)
            remaining = length
            while remaining:
                chunk = source.read(min(16 * 1024, remaining))
                if not chunk:
                    break
                try:
                    self.wfile.write(chunk)
                    self.wfile.flush()
                except (BrokenPipeError, ConnectionResetError):
                    break
                remaining -= len(chunk)
                if slow:
                    time.sleep(0.05)

    def bytes_response(self, status: int, body: bytes, content_type: str, head: bool = False) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if not head:
            self.wfile.write(body)

    def json_response(self, status: int, value: Any, head: bool = False) -> None:
        self.bytes_response(status, canonical(value), "application/json", head)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--bind", default="127.0.0.1:18081")
    parser.add_argument("--work-root", required=True)
    parser.add_argument("--fixtures", required=True)
    parser.add_argument("--ffmpeg", required=True)
    parser.add_argument("--ffprobe", required=True)
    parser.add_argument("--identity")
    parser.add_argument("--bearer-token")
    args = parser.parse_args()
    host, port = args.bind.rsplit(":", 1)
    server = ThreadingHTTPServer((host, int(port)), Handler)
    server.state = State(args)  # type: ignore[attr-defined]
    try:
        server.serve_forever()
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
