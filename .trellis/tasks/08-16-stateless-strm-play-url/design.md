# Technical Design: Stateless STRM Playback URL

## Boundary

Keep the existing `ProviderRegistry` and `resolve_stream` flow. Add only a second route shape and a small parser in `src/routes.rs`; keep `/resolve?url=...` for compatibility. No new storage, token, cache, proxy transport, or dependency is needed.

## URL contract

Canonical `.strm` content:

```text
https://prism.example/resolve/https/www.youtube.com/watch?v=abc123&list=xyz
```

The first two path segments are the target scheme and host. The remaining escaped path and the request's raw query belong to the target URL. `format=json` is not a path-mode control parameter; path mode is playback-only. The existing query mode may retain its current debug JSON behavior.

## Parsing and validation

1. Match `/resolve/{scheme}/{host}` and `/resolve/{scheme}/{host}/{*path}`.
2. Read the original request URI so escaped path bytes survive parsing.
3. Percent-decode only scheme and host segments; leave the remaining escaped path untouched.
4. Require `http` or `https`, a non-empty valid host, and reject userinfo/whitespace/invalid authority.
5. Rebuild `scheme://host[/escaped-path][?raw-query]` and pass it to the existing registry.
6. Reuse existing provider resolution and error handling.
7. Validate the resolved `Location` as `http` or `https` before responding; return an error otherwise.

The parser must follow Resin's useful invariant: split fixed prefix segments, preserve the escaped remainder, and preserve raw query bytes. It must not copy Resin authentication or sticky-account semantics.

## Response behavior

Successful path requests use the existing temporary redirect behavior (currently Axum 307) and add `Cache-Control: no-store, private` so a time-limited CDN URL is not treated as permanent. The server remains stateless: every request reconstructs the source URL and invokes the external Provider.

## Compatibility and deployment

- Existing RSS/M3U output continues to emit the query form until a separate formatter migration is requested.
- `.strm` documentation uses the path form.
- The endpoint is for private/LAN/VPN or reverse-proxy-protected deployments. Public authentication and rate limiting are deployment concerns and are not added here.

## Risks and rollback

- Axum wildcard matching and URI escaping are the main compatibility risks; parser tests cover them.
- If a target client rejects 307, change only the redirect status in the shared response helper to 302; do not redesign the URL contract.
- Rollback is removing the two path routes and parser; the existing query route remains untouched.
