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
