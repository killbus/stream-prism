# Preserve provider execution errors

## Goal

Stop collapsing nonzero ytdlp wrapper exits into generic invalid-stream 502 responses.

## Requirements

- Treat a wrapper response with a numeric nonzero `exit_code` as provider execution failure before mapping `stdout`.
- Map wrapper timeout (`exit_code = -1`) to HTTP 504 and other execution failures to HTTP 502.
- Return a safe, specific client message while retaining the first stderr line in service logs.
- Log resolution success only after URL validation and do not log full signed stream URLs.
- Preserve compatibility with provider responses that do not contain an `exit_code` field.

## Acceptance Criteria

- [ ] `exit_code = 1` cannot reach stream URL validation as an apparent success.
- [ ] `exit_code = -1` produces 504; other nonzero values produce 502.
- [ ] `exit_code = 0` and providers without an exit code retain existing success behavior.
- [ ] Regression tests cover response-envelope validation and HTTP status/message mapping.
- [ ] Rust 1.96 fmt, full Clippy, tests, and Docker build pass.

## Notes

- `ytdlp-http-wrapper` intentionally returns HTTP 200 when the process ran; `exit_code` carries process success/failure.
- Do not add YouTube-specific ID validation or change the wrapper API in this task.
- Final history must autosquash into `c70317d`; no additional permanent commit.
