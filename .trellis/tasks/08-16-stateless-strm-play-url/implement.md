# Implementation Plan: Stateless STRM Playback URL

## Ordered checklist

1. Add a small URI parser/helper in `src/routes.rs` that reconstructs a target URL from scheme, host, escaped remainder, and raw query.
2. Register exact-host and wildcard path variants under `/resolve`, forwarding both to a shared resolve-and-redirect helper.
3. Keep `/resolve?url=...` behavior and its optional JSON debug response unchanged.
4. Validate target scheme/authority and resolved `Location`; add `Cache-Control: no-store, private` on redirects.
5. Add parser and routing tests in `tests/routing_tests.rs` for valid reconstruction, escaped path, query preservation, host:port, invalid input, and query compatibility.
6. Update README/SPECS with the `.strm` path contract, private deployment boundary, and no-token/no-state guarantees.

## Validation

```bash
cargo fmt --check
cargo test
cargo clippy --all-targets --all-features -- -D warnings
```

If the environment lacks Cargo, install/use the repository Rust toolchain before claiming the gate passed.

## Risk points

- `src/routes.rs` route precedence and URI escaping.
- `tests/routing_tests.rs` request URI encoding.
- README/SPECS examples must not reintroduce 301, token, proxy, or WebDAV scope.

## Deliberate deferrals

- No proxy stream mode until a real Provider/client failure demonstrates that redirect is insufficient.
- No cache or stateful `AppState` refactor; this task follows the confirmed A2 deployment boundary.
