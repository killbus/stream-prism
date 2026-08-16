# Harden GitHub workflows

## Goal

Apply the minimal workflow fixes proven by comparison with Pumpkin, ytdlp-http-wrapper, and cookiecloud-sync.

## Requirements

- Pin CI to the repository's Rust 1.96 toolchain.
- Run Clippy across all targets and features, matching the backend quality spec.
- Grant only the GitHub contents permission required to create releases and upload assets.
- Keep the local toolchain pin from causing a duplicate Rust download in the Docker builder.
- Keep the existing sibling-style CI, Docker, and release topology; do not import Pumpkin-only jobs without a project requirement.

## Acceptance Criteria

- [ ] `rust-toolchain.toml` is tracked and pins Rust 1.96 with rustfmt and Clippy.
- [ ] CI runs `cargo fmt --check`, full-scope Clippy, tests, dependency audit, and Docker smoke build.
- [ ] Both release jobs can write GitHub release contents.
- [ ] Docker uses the Rust 1.96 base image toolchain without reinstalling it after `COPY . .`.
- [ ] Workflow YAML parses and the matching local Rust and Docker checks pass.

## Notes

- Comparison evidence: `../ytdlp-http-wrapper`, Pumpkin at `4ec5eb8a`, and cookiecloud-sync at `72feff73`.
- `workflow_dispatch` is not automatic retry; existing Actions rerun support is sufficient for transient failures.
