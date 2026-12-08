# syntax=docker/dockerfile:1
# desk-server image. Build from main/ (the Cargo workspace root):
#   docker build -f server/Dockerfile -t desk-server .

FROM rust:1.97.1-slim-bookworm AS build
WORKDIR /src
# Workspace manifests + every member (cargo resolves the whole workspace; only the server is built).
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY crates crates
COPY server server
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p desk-server \
    && cp target/release/desk-server /desk-server

# glibc + CA-free (TLS roots are compiled in via rustls/webpki-roots), no shell, non-root.
FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /desk-server /desk-server
ENV BIND_ADDR=0.0.0.0:8080 LOG_FORMAT=json
EXPOSE 8080
USER nonroot
ENTRYPOINT ["/desk-server"]
