# Research: GitHub Actions workflow comparison

- Query: Check whether StreamPrism should adopt workflow practices from `Pumpkin-MC/Pumpkin`, sibling `../ytdlp-http-wrapper`, and `killbus/cookiecloud-sync`.
- Scope: mixed (local repository, sibling repository, and upstream GitHub workflow YAML)
- Date: 2026-08-16

## Findings

### Files found

| File | Description |
| --- | --- |
| `.github/workflows/ci.yml:1-46` | StreamPrism CI: stable Rust toolchain, fmt/clippy/test, `cargo-audit`, and a cached Buildx smoke build. |
| `.github/workflows/docker.yml:1-183` | StreamPrism GHCR/Docker Hub multi-arch image build, per-architecture registry cache, and manifest merge. |
| `.github/workflows/release.yml:1-46` | StreamPrism tag-triggered five-target release binary upload. |
| `rust-toolchain.toml:1-4` | Repository toolchain pin (`1.96`, rustfmt, clippy). |
| `../ytdlp-http-wrapper/.github/workflows/ci.yml:1-45` | Sibling CI; same shape as StreamPrism but no audit step. |
| `../ytdlp-http-wrapper/.github/workflows/docker.yml:1-183` | Sibling multi-arch publishing workflow; same structure as StreamPrism with a different Docker Hub image name. |
| `../ytdlp-http-wrapper/.github/workflows/release.yml:1-46` | Same release matrix, uploading the sibling binary. |
| `../ytdlp-http-wrapper` (workflow directory) | No Dependabot, spelling, Nix, or other workflow was present. |

### StreamPrism versus the sibling and cookiecloud-sync

`killbus/cookiecloud-sync` at commit `72feff73fcc1f449e8ec05f3bd3e2c564a471bd3` has the same three workflows and essentially the same YAML as `../ytdlp-http-wrapper`:

- [ci.yml](https://github.com/killbus/cookiecloud-sync/blob/72feff73fcc1f449e8ec05f3bd3e2c564a471bd3/.github/workflows/ci.yml) runs checkout, `dtolnay/rust-toolchain@v1` with `stable`, `Swatinem/rust-cache@v2`, fmt, clippy, and test; it has no dependency audit (`ci.yml:20-32`).
- [docker.yml](https://github.com/killbus/cookiecloud-sync/blob/72feff73fcc1f449e8ec05f3bd3e2c564a471bd3/.github/workflows/docker.yml) publishes amd64/arm64 images to GHCR and optionally Docker Hub, then merges suffix tags (`docker.yml:13-183`).
- [release.yml](https://github.com/killbus/cookiecloud-sync/blob/72feff73fcc1f449e8ec05f3bd3e2c564a471bd3/.github/workflows/release.yml) uses the same tag trigger and five-target `taiki-e` release matrix (`release.yml:3-46`).

Therefore StreamPrism has already adopted the sibling/cookiecloud workflow baseline. The only material CI improvement over the sibling is the `actions-rust-lang/audit@v1` step (`.github/workflows/ci.yml:32`). No wholesale copy is needed.

### Practices worth selectively borrowing from Pumpkin

The current Pumpkin `master` HEAD is `4ec5eb8a45e90640fde9244213487e3876071835`.

1. **Explicit release permissions (recommended).** Pumpkin's release-producing job declares `permissions: contents: write` before creating a release (the [rust workflow](https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/workflows/rust.yml), `draft_release` job). StreamPrism's `.github/workflows/release.yml:11-21` leaves token permissions to repository defaults even though `taiki-e/create-gh-release-action@v1` must create a release and `upload-rust-binary-action@v1` uploads assets. Add the smallest per-job `contents: write` permission if release runs are expected to work in repositories whose default `GITHUB_TOKEN` is read-only. Keep CI/Docker permissions separate; StreamPrism's Docker jobs already scope package publishing (`docker.yml:24-26`, `111-115`).

2. **Unused-dependency detection (optional, low urgency).** Pumpkin's [rust.yml](https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/workflows/rust.yml) has a `cargo-machete` job (`machete` job) before clippy. This is useful for dependency drift, but it adds a third-party action and a separate runner. StreamPrism's dependency list is small and its existing audit step covers vulnerabilities, not unused declarations; add only if dependency churn becomes a recurring problem.

3. **Broader lint/test matrix (not needed now).** Pumpkin splits formatting, dependency check, debug/release clippy, multi-OS `cargo nextest`, doctests, and release builds into dependent jobs ([rust.yml](https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835), `format` through `build_release`). StreamPrism is a small Linux Docker service; the single CI job (`ci.yml:16-32`) is cheaper and currently sufficient. A useful minimal parity change is `cargo clippy --all-targets --all-features -- -D warnings` because the repository quality spec asks for that command, while current CI invokes only `cargo clippy -- -D warnings` (`ci.yml:29-31`). Do not import nextest or a five-OS matrix without a portability requirement.

4. **Manual retry entry points (optional).** Pumpkin enables `workflow_dispatch` on Rust, Docker, Nix, and spelling workflows; StreamPrism only has push/PR or tag triggers (`ci.yml:3-7`, `docker.yml:3-6`, `release.yml:3-5`). Adding `workflow_dispatch` to CI/Docker is a cheap operational convenience for rerunning transient 429/5xx failures, but it is not an automatic retry mechanism and does not need new runtime code.

5. **Digest-based image promotion and attestations (defer).** Pumpkin's [docker.yml](https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/workflows/docker.yml) pushes each platform by digest, uploads digest artifacts, and creates a manifest list in a merge job (`docker-build-deploy`, `merge`). It requests `attestations: write` and `id-token: write`. StreamPrism already builds independently on native amd64/arm64 runners and merges explicit suffix tags (`docker.yml:13-183`), matching the sibling pattern. Digest promotion is a stronger supply-chain/publish primitive, but copying only the permissions without an attestation action would add no value; defer until image provenance/signing is an explicit requirement.

6. **Spelling/Nix workflows are not applicable by default.** Pumpkin's [typos.yml](https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/workflows/typos.yml) runs `crate-ci/typos@v1.49.0`; [nix.yml](https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde4213487e3876071835/.github/workflows/nix.yml) validates a Nix flake. StreamPrism has no Nix files and no spelling policy, so neither should be copied as part of this audit.

7. **Dependency-update automation.** Pumpkin has [`.github/dependabot.yml`](https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/dependabot.yml) with weekly `devcontainers`, `github-actions`, and `docker` updates (`dependabot.yml:7-20`), but it omits the `cargo` ecosystem. Neither StreamPrism nor the sibling has a Dependabot configuration. If automated maintenance is desired, add a minimal weekly `github-actions`, `docker`, and `cargo` configuration; this is a repository-maintenance enhancement, not a prerequisite for the current workflows.

### Recommended disposition

| Priority | Change | Reason |
| --- | --- | --- |
| P1 | Add explicit `permissions: contents: write` to the release jobs (or verify the repository default is write). | Prevent release creation/asset upload failures under read-only token defaults while keeping least privilege. |
| P2 | Change CI clippy command to `cargo clippy --all-targets --all-features -- -D warnings`. | Matches the checked-in backend quality command and catches feature/target-specific lint failures. |
| P2 | Make the Rust CI toolchain intent explicit (`1.96`) instead of saying `stable`, or document that `rust-toolchain.toml` is authoritative. | Avoids misleading drift between the CI action and the repository pin. |
| P3 | Add `workflow_dispatch` to CI/Docker for manual reruns; optionally add Dependabot. | Operational convenience and maintenance automation; neither changes production behavior. |
| Defer | Pumpkin's `cargo-machete`, nextest/OS matrix, Nix/typos, and digest-attestation rewrite. | Extra runners/dependencies or a different release/security scope without a current requirement. |

## External references

- Pumpkin workflows (master, fetched 2026-08-16; HEAD `4ec5eb8a45e90640fde9244213487e3876071835`):
  - https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/workflows/rust.yml
  - https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/workflows/docker.yml
  - https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/workflows/nix.yml
  - https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/workflows/typos.yml
  - https://github.com/Pumpkin-MC/Pumpkin/blob/4ec5eb8a45e90640fde9244213487e3876071835/.github/dependabot.yml
- cookiecloud-sync workflows (main, fetched 2026-08-16; HEAD `72feff73fcc1f449e8ec05f3bd3e2c564a471bd3`):
  - https://github.com/killbus/cookiecloud-sync/blob/72feff73fcc1f449e8ec05f3bd3e2c564a471bd3/.github/workflows/ci.yml
  - https://github.com/killbus/cookiecloud-sync/blob/72feff73fcc1f449e8ec05f3bd3e2c564a471bd3/.github/workflows/docker.yml
  - https://github.com/killbus/cookiecloud-sync/blob/72feff73fcc1f449e8ec05f3bd3e2c564a471bd3/.github/workflows/release.yml

## Related specs

- `.trellis/spec/backend/quality-guidelines.md` requires `cargo test` and `cargo clippy --all-targets --all-features -- -D warnings`.
- `.trellis/tasks/07-08-team-a-systematic-audit/prd.md` engineering checks A1-A5 cover toolchain, lint, tests, CI, and Docker.

## Caveats / Not Found

- This is a workflow/configuration comparison only; no source, workflow, or sibling files were modified.
- GitHub action major tags (`@v6`, `@v7`, `@v1`) are mutable major references rather than commit SHAs. Pumpkin also uses `actions/checkout@v7`, `cargo-machete@main`, and `taiki-e/install-action@nextest`; those are not safer pinning examples.
- The recommendation to add release write permissions assumes repository/org defaults may be read-only; verify the effective Actions permission setting before changing it.
- Current StreamPrism Docker publishing is intentionally the sibling/cookiecloud pattern. Pumpkin's digest/attestation pipeline is a possible future supply-chain track, not evidence that the existing publish path is currently broken.
