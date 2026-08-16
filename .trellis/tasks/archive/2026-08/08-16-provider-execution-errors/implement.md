# Implementation

1. Add typed provider execution failure and envelope validation at `invoke_action`.
2. Return typed provider errors from registry methods and map execution failures in `/resolve`.
3. Move successful resolution logging after URL validation and log host only.
4. Add focused unit/regression tests.
5. Run fmt, full Clippy, tests, Docker build, and check review.
6. Update the backend error contract, archive without commit, fixup/autosquash `c70317d`, and push with lease.
