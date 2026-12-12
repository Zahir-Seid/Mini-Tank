# ---- Build stage ----
# Edition 2024 + let-chains need a recent stable toolchain.
FROM rust:slim AS builder

WORKDIR /app

# Install system deps
RUN apt-get update && apt-get install -y \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

# Copy manifests first for layer caching. Every workspace member needs a
# manifest (and a dummy target) before `cargo build` can resolve the workspace.
COPY Cargo.toml Cargo.lock ./
COPY core/Cargo.toml core/
COPY server/Cargo.toml server/
COPY client/Cargo.toml client/

# The dummy server target needs a real `main`: the cache build below compiles
# the binary, and an empty main.rs fails with E0601.
RUN mkdir -p core/src server/src client/src/bin \
    && touch core/src/lib.rs client/src/main.rs client/src/bin/spike.rs \
    && echo 'fn main() {}' > server/src/main.rs

# Cache third-party dependencies for the server binary.
RUN cargo build --release -p mini-Tank

# Copy real sources and rebuild only the workspace crates.
COPY core ./core
COPY server ./server
RUN touch core/src/lib.rs server/src/main.rs && cargo build --release -p mini-Tank

# ---- Runtime stage ----
FROM debian:bookworm-slim AS runtime

WORKDIR /app

RUN apt-get update && apt-get install -y \
    libssl3 \
    ca-certificates \
    # Staging runs an ephemeral Redis inside this container (no add-on host).
    redis-server \
    redis-tools \
    && rm -rf /var/lib/apt/lists/* \
    # Run as an unprivileged user; the binary is read/execute only.
    && useradd --system --uid 10001 --home-dir /app --shell /usr/sbin/nologin minitank

# Copy binary from builder
COPY --from=builder /app/target/release/mini-Tank ./mini-tank
COPY entrypoint.sh ./entrypoint.sh

# No baked-in .env: secrets come from the environment (compose or orchestrator).
ENV RUST_LOG=warn

USER minitank

EXPOSE 3000

ENTRYPOINT ["/bin/sh", "/app/entrypoint.sh"]
CMD ["./mini-tank"]
