# Design

## Boundary

`ProviderRegistry::invoke_action` is the first StreamPrism boundary that sees the complete wrapper envelope. It will reject numeric nonzero `exit_code` values before `stdout` reaches the mapper. Responses without that field remain provider-compatible.

`ProviderError::Execution` carries the exit code and one trimmed, bounded stderr line. `resolve_target` maps timeout to 504 and other execution failures to 502. Existing mapping failures and provider lookup behavior are unchanged.

Resolution success is logged only after HTTP URL validation, using the destination host rather than the signed URL.

## Compatibility

- Wrapper HTTP contract remains unchanged.
- Provider manifests remain unchanged.
- Successful redirect and JSON response contracts remain unchanged.
- No retry policy or platform-specific URL validation is introduced.

## History

Archive the task without auto-commit, create a temporary fixup commit targeting `c70317d`, then autosquash from its parent and force-push with lease.
