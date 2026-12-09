# ---- Build stage ----
# Edition 2024 + let-chains need a recent stable toolchain.
FROM rust:slim AS builder

WORKDIR /app

# Install system deps
RUN apt-get update && apt-get install -y \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

# Copy manifests first for layer caching
COPY Cargo.toml Cargo.lock ./

# Create dummy main to cache dependencies
RUN mkdir src && echo "fn main() {}" > src/main.rs
RUN cargo build --release
RUN rm -rf src

# Copy real source
COPY src ./src

# Build real binary
RUN touch src/main.rs && cargo build --release

# ---- Runtime stage ----
FROM debian:bookworm-slim AS runtime

WORKDIR /app

RUN apt-get update && apt-get install -y \
    libssl3 \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    # Run as an unprivileged user; the binary is read/execute only.
    && useradd --system --uid 10001 --home-dir /app --shell /usr/sbin/nologin minitank

# Copy binary from builder
COPY --from=builder /app/target/release/mini-Tank ./mini-tank

# No baked-in .env: secrets come from the environment (compose or orchestrator).
ENV RUST_LOG=minitank=info

USER minitank

EXPOSE 3000

CMD ["./mini-tank"]
