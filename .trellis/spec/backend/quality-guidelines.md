# Quality Guidelines

> Code quality standards for backend development.

---

## Overview

<!--
Document your project's quality standards here.

Questions to answer:
- What patterns are forbidden?
- What linting rules do you enforce?
- What are your testing requirements?
- What code review standards apply?
-->

(To be filled by the team)

## StreamPrism Verification

Run the Rust checks from the Rust 1.96 toolchain:

```text
cargo test
cargo clippy --all-targets --all-features -- -D warnings
```

The Alpine Docker builder uses native-tls and emits a static musl binary, so
its builder stage must install `openssl-dev`, `openssl-libs-static`, and
`pkgconf`. The runtime image only needs CA certificates and `dumb-init`.

## CI and Docker Workflow Contract

### 1. Scope / Trigger

This contract applies when changing `.github/workflows/`, `Dockerfile`, or
the repository Rust toolchain.

### 2. Signatures

- CI Rust job: `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`, and dependency audit.
- Docker job: `docker buildx build` using `Dockerfile` and the Rust 1.96 Alpine builder.
- Release jobs: create a GitHub release and upload binary assets.

### 3. Contracts

- `rust-toolchain.toml` pins Rust 1.96 with `rustfmt` and `clippy`.
- Release jobs require `permissions: contents: write`; CI and Docker retain least-privilege permissions.
- `rust-toolchain.toml` is excluded from the Docker build context because the base image already supplies the pinned 1.96 toolchain.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Formatting drift | CI fails at `cargo fmt --check` |
| Feature/target lint failure | CI fails at full-scope Clippy |
| Missing release write permission | Release workflow is invalid and must be fixed before publishing |
| Toolchain file copied into builder | Fix `.dockerignore` before accepting the build |

### 5. Good/Base/Bad Cases

- Good: CI and Docker use Rust 1.96; Docker builds without a second toolchain download.
- Base: transient registry failure; rerun the failed workflow job.
- Bad: use `stable` in CI or copy the local toolchain file into the builder.

### 6. Tests Required

- Run the four CI Rust checks under Rust 1.96.
- Parse all workflow YAML files.
- Build the Docker image and request `/health` from a started container.

### 7. Wrong vs Correct

Wrong: `toolchain: stable` and a Docker context containing `rust-toolchain.toml`.

Correct: `toolchain: "1.96"`, full-scope Clippy, and `rust-toolchain.toml`
excluded by `.dockerignore`.

---

## Forbidden Patterns

<!-- Patterns that should never be used and why -->

(To be filled by the team)

---

## Required Patterns

<!-- Patterns that must always be used -->

(To be filled by the team)

---

## Testing Requirements

<!-- What level of testing is expected -->

(To be filled by the team)

---

## Code Review Checklist

<!-- What reviewers should check -->

(To be filled by the team)
