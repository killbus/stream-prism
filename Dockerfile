# syntax=docker/dockerfile:1
FROM rust:1.96-alpine@sha256:a41f7740f8b45d45795624eec13a8b42263cc700f19f7e4e86e04d3dda08a479 AS chef
RUN apk add --no-cache openssl-dev openssl-libs-static pkgconf
RUN cargo install cargo-chef --version 0.1.77 --locked

FROM chef AS planner
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo "fn main() {}" > src/main.rs && \
    cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
WORKDIR /app
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --locked --release --recipe-path recipe.json
COPY . .
RUN cargo build --locked --release && \
    cp target/release/stream-prism /app/stream-prism

FROM alpine:3.23@sha256:fd791d74b68913cbb027c6546007b3f0d3bc45125f797758156952bc2d6daf40

RUN apk add --no-cache ca-certificates dumb-init

WORKDIR /app
COPY --from=builder /app/stream-prism /app/stream-prism

# Default environment configuration
ENV RUST_LOG=info \
    WEB_HOST=0.0.0.0 \
    WEB_PORT=8080

EXPOSE 8080

ENTRYPOINT ["dumb-init", "/app/stream-prism"]
