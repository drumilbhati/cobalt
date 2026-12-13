FROM rust:1-bookworm AS builder

WORKDIR /app
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY services ./services

RUN rustup toolchain install beta --profile minimal \
    && cargo build --release --locked -p cobalt-control-plane

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/target/release/cobalt-control-plane /usr/local/bin/cobalt-control-plane

ENV BIND_ADDR=0.0.0.0:8080
EXPOSE 8080

CMD ["cobalt-control-plane"]
