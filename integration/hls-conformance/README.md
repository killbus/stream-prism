# Reference Present v2 HLS preflight

This directory is integration-only release infrastructure. It is not a bundled
production presenter. The service owns source downloads, ffmpeg supervision,
published HLS segments, retention, and cleanup; StreamPrism Core remains a
control plane and never handles media bytes.

The GitHub `release-preflight` workflow is the authoritative execution path. It
uses the SHA-256-pinned ffmpeg archive in `ffmpeg.lock.json`, creates real split
video/audio inputs, packages the committed presenter deterministically, and
runs two stages that cannot be skipped:

1. Direct Presenter RPC conformance proves split-source probing, finite HLS VOD,
   `ENDLIST`, MIME, GET/HEAD, middle/end decoding, disconnect/reconnect,
   lifetime, and idempotency. Only a passing immutable report may be trusted.
2. The evidence generator calls StreamPrism's production digest methods to emit
   the allowlisted record, trust bundle, deployment file, and exact handshake.
   The packaged Core binary then runs the public HLS and 307 flow twice.

Generated media, logs, trust data, and reports belong under an explicitly
provided work root such as `$RUNNER_TEMP/stream-prism-hls`; the harness rejects
implicit system temporary directories. The retained evidence set is verified by
`SHA256SUMS` and is bound to the full candidate/main commit SHA.

Local lightweight checks (no ffmpeg or Rust build):

```sh
python3 -m py_compile integration/hls-conformance/*.py scripts/release_artifacts.py
python3 integration/hls-conformance/preflight.py verify-lock \
  --lock integration/hls-conformance/ffmpeg.lock.json
```

Full execution is intentionally GitHub-only and fails closed if the locked
tooling, real-media assertion, trusted record, Core readiness, or either E2E
iteration is unavailable.
