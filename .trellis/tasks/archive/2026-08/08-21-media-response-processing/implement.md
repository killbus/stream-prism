# Implementation plan: Composable media response processing

## Preconditions

- Present the converged planning summary and receive fresh implementation
  approval.

## Ordered Work

1. Add normalized media-resolution and processor contract types.
2. Replace provider stream response guessing with required explicit direct or
   component mappings; migrate the schema and every shipped manifest.
3. Replace mapper tests with explicit direct, split video/audio, missing
   component, unknown-field, and invalid-URL cases.
4. Add a processor HTTP client with request/response size limits, timeout,
   idempotency key, redacted diagnostics, and bounded retry behavior.
5. Update `ProviderRegistry::resolve_stream` to select the direct or one-step
   processor path and return a typed final playback target.
6. Replace unversioned resolve routing with `GET /v1/play/*target` and
   `POST /v1/resolve`; update error mapping and remove query-multiplexed JSON.
7. Update RSS/M3U URL generation, migrate shipped direct provider mappings,
   and add a documented YouTube composite fixture without embedding yt-dlp
   knowledge in Rust.
8. Add mock-server integration tests for processor success, invalid output,
   timeout, disconnect, retryable status, non-retryable status, and stable
   idempotency.
9. Add processor protocol/conformance documentation and deterministic
   in-process mock processor fixtures. Do not add a reference processor.
10. Update README, SPECS, example manifests, and security/deployment guidance.

## Validation

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
```

Additional contract checks:

- JSON schema accepts explicit direct/composite manifests and rejects legacy
  implicit or unknown processor fields.
- `/v1/play` status/header tests pass and every unversioned resolve form is 404.
- `/v1/resolve` versioned JSON and RSS/M3U canonical URL tests pass.
- Processor retry tests prove attempt count and stable idempotency keys.
- No test depends on Emby, Kodi, Chromecast, or external public media.
- Mock processor tests require no external endpoint, media download, ffmpeg,
  Emby, or Kodi.

## Risk and Rollback Points

- **Internal return-type change:** update all mapper/provider/route callers in
  one commit-sized unit and retain direct regression tests.
- **Breaking manifest migration:** schema, serde types, shipped manifests, and
  fixtures land atomically; no dual parser is retained.
- **Retry duplicates:** do not enable POST retries without the idempotency
  contract and stable-key tests.
- **Signed URL leakage:** inspect logs and failure strings before quality gate.
- **YouTube selector regression:** keep an explicit direct fallback and a
  provider payload construction test.

Processor rollback is configuration-first: disable the processor and restore
an explicit direct selector. Public API rollback requires regenerating `.strm`
URLs because no compatibility alias is retained. Core stores no session state.

## Verification Evidence

- Work commits: `810f2fa` (Core feature) and `b41b149` (protocol/spec docs).
- Security remediation: `57e1b89` updates `h2` to `0.4.16` for
  `RUSTSEC-2026-0258`, with no unrelated lockfile resolution changes.
- GitHub CI run `32492748156` passed formatting, strict Clippy, the complete
  Rust test suite, dependency audit, and the CI Docker job.
- GitHub Docker run `32492748188` passed its multi-platform build and merge
  workflow.
- Emby for Kodi Next Gen remains an explicitly manual downstream handoff and
  is not claimed by the Core acceptance suite.

## Review Gates

- Verify cross-layer flow: manifest -> mapper -> resolution -> processor ->
  route response.
- Verify direct providers remain processor-independent and every shipped
  provider declares an explicit stream mapping.
- Verify every new error variant has a safe route mapping and a test.
- Verify documentation does not claim Emby/Kodi automated compatibility.
